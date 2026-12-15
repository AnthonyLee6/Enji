//! A single decoder supplies preallocated stereo frames to AVAudioSourceNode.
//! Neither network reads, codec work, wakeups nor producer locks run in render.
use crate::watch_health::HEALTH;
use rodio::{Sink, Source, source::UniformSourceIterator};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::Duration,
};

pub(crate) const RATE: u32 = 48_000;
type Stereo = [f32; 2];
const BLOCK: usize = RATE as usize / 50; // 20 ms
const STEADY: usize = 55 * BLOCK; // 1.1 s in the existing ring, 600 ms left after a normal sleep
const CAPACITY: usize = 72 * BLOCK; // 1.44 s during a transition, 540 KiB total
const PREROLL: usize = 3 * BLOCK; // no extra startup latency
const REFILL_AFTER: Duration = Duration::from_millis(500);
const TRANSITION_REFILL: Duration = Duration::from_millis(300);

type Input = Box<dyn Iterator<Item = f32> + Send>;

/// Convert once, before the sink. A rodio queue starts with an empty mono
/// source and reports artificial 512-sample spans. Converting the queue
/// would repeatedly restart interpolation, even in the middle of a song.
pub fn stereo(source: impl Source<Item = f32> + Send + 'static) -> impl Source<Item = f32> + Send {
    UniformSourceIterator::<_, f32>::new(source, 2, RATE)
}

struct State {
    writer: Producer<Stereo>,
    next_input: Option<Input>,
    running: bool,
    seeking: bool,
    closed: bool,
    epoch: u64,
    silent_tail: usize,
}

impl State {
    fn publish(&mut self, block: &[Stereo]) {
        // Only the decoder produces. Space was checked before decoding.
        if self.writer.push_entire_slice(block).is_ok() {
            self.silent_tail = if block.iter().all(|&frame| frame == [0.0; 2]) {
                (self.silent_tail + block.len()).min(CAPACITY)
            } else {
                0
            };
        }
    }

    fn queued(&self, ended: bool) -> usize {
        let frames = CAPACITY - self.writer.slots();
        if ended {
            frames.saturating_sub(self.silent_tail)
        } else {
            frames
        }
    }
}

struct Render {
    reader: Consumer<Stereo>,
    primed: bool,
}

pub(crate) struct Pcm {
    // Only the callback and an explicit flush touch the consumer. A seek
    // may briefly mute it, but even a stalled decoder cannot lock it out.
    render: Mutex<Render>,
    state: Mutex<State>,
    changed: Condvar,
}

impl Default for Pcm {
    fn default() -> Self {
        let (writer, reader) = RingBuffer::new(CAPACITY);
        Self {
            render: Mutex::new(Render {
                reader,
                primed: false,
            }),
            state: Mutex::new(State {
                writer,
                next_input: None,
                running: false,
                seeking: false,
                closed: false,
                epoch: 0,
                silent_tail: 0,
            }),
            changed: Condvar::new(),
        }
    }
}

impl Pcm {
    pub fn new(source: impl Iterator<Item = f32> + Send + 'static) -> Result<Arc<Self>, String> {
        let pcm = Arc::new(Self::default());
        let worker = Arc::clone(&pcm);
        std::thread::Builder::new()
            .name("enji-pcm".into())
            .spawn(move || {
                // Only this dedicated playback thread handles user-initiated decoding.
                // It sleeps between bursts and waits indefinitely when paused.
                #[cfg(target_os = "watchos")]
                unsafe {
                    let _ = libc::pthread_set_qos_class_self_np(
                        libc::qos_class_t::QOS_CLASS_USER_INITIATED,
                        0,
                    );
                }
                let mut source: Input = Box::new(source);
                let mut block = [[0.0; 2]; BLOCK];
                let mut state = worker.lock();
                loop {
                    if state.closed {
                        return;
                    }
                    if let Some(next) = state.next_input.take() {
                        // Dropping the old decoder may close a file. Keep it
                        // outside both locks, just like the actual decode.
                        drop(state);
                        source = next;
                        state = worker.lock();
                        continue;
                    }
                    if !state.seeking && !state.running {
                        state = worker
                            .changed
                            .wait(state)
                            .unwrap_or_else(|e| e.into_inner());
                        continue;
                    }
                    let free = state.writer.slots();
                    if !state.seeking && free < CAPACITY - STEADY + BLOCK {
                        // A scene notification still wakes the decoder immediately.
                        // Keep the shorter sleep and full reserve during the transition.
                        let transition = HEALTH.changing_scene();
                        if !transition || free < BLOCK {
                            let delay = if transition { TRANSITION_REFILL } else { REFILL_AFTER };
                            state = worker
                                .changed
                                .wait_timeout(state, delay)
                                .unwrap_or_else(|e| e.into_inner())
                                .0;
                            continue;
                        }
                    }
                    let epoch = state.epoch;
                    drop(state);
                    for frame in &mut block {
                        *frame = [source.next().unwrap_or(0.0), source.next().unwrap_or(0.0)];
                    }
                    state = worker.lock();
                    if state.seeking {
                        // Drive rodio's seek acknowledgement even with hardware off.
                        state = worker
                            .changed
                            .wait_timeout(state, Duration::from_millis(3))
                            .unwrap_or_else(|e| e.into_inner())
                            .0;
                    } else if state.epoch == epoch {
                        // Keep the in-flight block on pause, discard it on a seek/stop.
                        state.publish(&block);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(pcm)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn scene_changed(&self) {
        HEALTH.transition();
        self.changed.notify_one();
    }

    /// The watch plays one track at a time. Swap queues between blocks,
    /// avoiding a dynamic mix and source-list drain on every sample.
    pub fn sink(&self) -> Sink {
        let (sink, queue) = Sink::new_idle();
        self.reset(|s| {
            s.running = false;
            s.next_input = Some(Box::new(queue));
        });
        sink
    }

    pub fn run(&self, on: bool) {
        self.lock().running = on;
        self.changed.notify_one();
    }

    fn reset(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        change(&mut state);
        state.epoch = state.epoch.wrapping_add(1);
        state.silent_tail = 0;
        let mut render = self.render.lock().unwrap_or_else(|e| e.into_inner());
        render.primed = false;
        let remaining = render.reader.slots();
        if let Ok(chunk) = render.reader.read_chunk(remaining) {
            chunk.commit_all();
        }
        self.changed.notify_one();
    }

    pub fn stop(&self) {
        self.reset(|s| {
            s.running = false;
            s.next_input = Some(Box::new(std::iter::empty()));
        });
    }
    pub fn seek(&self, on: bool) {
        self.reset(|s| s.seeking = on);
    }
    pub fn close(&self) {
        self.reset(|s| s.closed = true);
    }

    /// Never scan or lock the render queue when checking the tail of a song.
    pub fn buffered(&self, ended: bool) -> Duration {
        Duration::from_secs_f64(self.lock().queued(ended) as f64 / f64::from(RATE))
    }

    /// The two slices are the parts before and after a ring wrap.
    fn render(&self, frames: usize, write: impl FnOnce(&[Stereo], &[Stereo])) -> bool {
        let Ok(mut render) = self.render.try_lock() else {
            return false;
        };
        let available = render.reader.slots();
        if frames == 0 {
            return false;
        }
        if available < frames || (!render.primed && available < PREROLL) {
            if render.primed {
                HEALTH.underrun();
                render.primed = false;
            }
            return false;
        }
        render.primed = true;
        let Ok(chunk) = render.reader.read_chunk(frames) else {
            return false;
        };
        let (first, second) = chunk.as_slices();
        write(first, second);
        chunk.commit_all();
        true
    }

    pub fn planar(&self, left: &mut [f32], right: &mut [f32]) -> bool {
        let frames = left.len().min(right.len());
        self.render(frames, |first, second| {
            let (la, lb) = left.split_at_mut(first.len());
            let (ra, rb) = right.split_at_mut(first.len());
            for (input, l, r) in [(first, la, ra), (second, lb, rb)] {
                for ((l, r), &[a, b]) in l.iter_mut().zip(r).zip(input) {
                    *l = a;
                    *r = b;
                }
            }
        })
    }

    pub fn interleaved(&self, out: &mut [f32], channels: usize) -> bool {
        if channels == 0 {
            return false;
        }
        self.render(out.len() / channels, |first, second| {
            for (frame, &[l, r]) in out
                .chunks_exact_mut(channels)
                .zip(first.iter().chain(second))
            {
                if channels == 1 {
                    frame[0] = (l + r) * 0.5;
                } else {
                    frame[0] = l;
                    frame[1] = r;
                    frame[2..].fill(0.0);
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn take(pcm: &Pcm, n: usize) -> Option<Vec<Stereo>> {
        let mut out = Vec::new();
        pcm.render(n, |a, b| {
            out.extend_from_slice(a);
            out.extend_from_slice(b);
        })
        .then_some(out)
    }

    #[test]
    fn stalled_decoder_does_not_hold_render_lock() {
        let (entered, started) = mpsc::channel();
        let (resume, blocked) = mpsc::channel();
        let pcm = Pcm::new(std::iter::once_with(move || {
            entered.send(()).unwrap();
            blocked.recv().unwrap();
            1.0
        }))
        .unwrap();
        pcm.run(true);
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(take(&pcm, 512).is_none());
        pcm.run(false);
        pcm.close();
        resume.send(()).unwrap();
    }

    #[test]
    fn watch_underrun_reprimes_and_seek_discards_old_audio() {
        let pcm = Pcm::default();
        pcm.lock().publish(&[[0.5; 2]; PREROLL - 1]);
        assert!(take(&pcm, 512).is_none());
        pcm.lock().publish(&[[0.5; 2]]);
        assert_eq!(take(&pcm, PREROLL - 1).unwrap().len(), PREROLL - 1);
        assert!(take(&pcm, 512).is_none());
        assert!(take(&pcm, 1).is_none());
        pcm.lock().publish(&[[0.2; 2]; PREROLL]);
        assert_eq!(take(&pcm, 1).unwrap(), vec![[0.5; 2]]);
        assert!(!pcm.buffered(true).is_zero());
        pcm.seek(true);
        assert!(pcm.buffered(true).is_zero());
        pcm.seek(false);
        assert!(take(&pcm, 1).is_none());
    }

    #[test]
    fn watch_render_drains_300ms_while_producer_is_blocked_and_preserves_the_tail() {
        let pcm = Pcm::default();
        let song = (0..STEADY)
            .map(|i| [i as f32, -(i as f32)])
            .collect::<Vec<_>>();
        pcm.lock().publish(&song);
        let mut offset = 0;
        {
            let _busy = pcm.lock();
            for size in [4096, 512, 1024, 4096, 2048, 4096] {
                assert_eq!(take(&pcm, size).unwrap(), song[offset..offset + size]);
                offset += size;
            }
        }
        pcm.run(false);
        pcm.run(true);
        pcm.lock().publish(&[[0.0; 2]; BLOCK]);
        assert!(!pcm.buffered(true).is_zero());
        assert_eq!(take(&pcm, STEADY - offset).unwrap(), song[offset..]);
        assert!(pcm.buffered(true).is_zero());
        pcm.stop();
        assert!(take(&pcm, 1).is_none());
    }

    #[test]
    fn watch_scene_change_tops_up_without_reset_or_paused_decode() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let pcm = Pcm::new(std::iter::from_fn(move || {
            let n = count.fetch_add(1, Ordering::Relaxed);
            Some(n as f32)
        }))
        .unwrap();
        pcm.run(true);
        let wait_for = |frames| {
            let start = std::time::Instant::now();
            while pcm.lock().queued(false) < frames {
                assert!(start.elapsed() < Duration::from_secs(3));
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        wait_for(STEADY);
        pcm.scene_changed();
        wait_for(CAPACITY);
        pcm.run(false);
        let start = calls.load(Ordering::Relaxed);
        let frames = take(&pcm, RATE as usize * 8 / 10).unwrap();
        for (i, frame) in frames.iter().enumerate() {
            assert_eq!(*frame, [(i * 2) as f32, (i * 2 + 1) as f32]);
        }
        pcm.scene_changed();
        std::thread::sleep(REFILL_AFTER + Duration::from_millis(25));
        assert_eq!(start, calls.load(Ordering::Relaxed));
        pcm.close();
    }

    #[test]
    fn watch_ring_wrap_handles_planar_stereo_mono_and_multichannel() {
        let pcm = Pcm::default();
        pcm.lock().publish(&vec![[1., 2.]; CAPACITY]);
        take(&pcm, CAPACITY - 2).unwrap();
        pcm.lock().publish(&[[3., 4.]; BLOCK]);
        let (mut l, mut r) = ([0.; 4], [0.; 4]);
        assert!(pcm.planar(&mut l, &mut r));
        assert_eq!(l, [1., 1., 3., 3.]);
        assert_eq!(r, [2., 2., 4., 4.]);
        let mut out = [-1.; 4];
        assert!(pcm.interleaved(&mut out, 4));
        assert_eq!(out, [3., 4., 0., 0.]);
        assert!(pcm.interleaved(&mut out, 1));
        assert_eq!(out, [3.5; 4]);
    }

    #[test]
    fn watch_steady_reserve_survives_a_late_transition_without_losing_frames() {
        let pcm = Pcm::default();
        let frames = (0..STEADY)
            .map(|n| [n as f32, -(n as f32)])
            .collect::<Vec<_>>();
        pcm.lock().publish(&frames);
        // A transition catches the decoder at the end of its normal sleep.
        let sleep = (REFILL_AFTER.as_secs_f64() * RATE as f64) as usize;
        assert_eq!(take(&pcm, sleep).unwrap(), &frames[..sleep]);
        let stall = RATE as usize * 525 / 1000;
        let _producer = pcm.lock();
        assert_eq!(take(&pcm, stall).unwrap(), &frames[sleep..sleep + stall]);
    }

    #[test]
    fn watch_single_sink_resamples_continuously_and_drops_old_track_on_switch() {
        use rodio::buffer::SamplesBuffer;
        let pcm = Pcm::new(std::iter::empty()).unwrap();
        let wait_for = |frames| {
            let start = std::time::Instant::now();
            while pcm.lock().queued(false) < frames {
                assert!(start.elapsed() < Duration::from_secs(3));
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let first = pcm.sink();
        let samples = (0..88200)
            .flat_map(|i| {
                let x = (i + 1) as f32 / 100000.0;
                [x, -x]
            })
            .collect::<Vec<_>>();
        first.append(stereo(SamplesBuffer::new(2, 44100, samples)));
        pcm.run(true);
        wait_for(STEADY);
        let mut heard = take(&pcm, BLOCK * 3).unwrap();
        pcm.run(false);
        first.pause();
        first.play();
        pcm.run(true);
        heard.extend(take(&pcm, STEADY - BLOCK * 3).unwrap());
        for (i, [left, right]) in heard.into_iter().enumerate() {
            let expected = (i as f32 * 44100.0 / RATE as f32 + 1.0) / 100000.0;
            assert!(
                (left - expected).abs() < 0.000001,
                "frame {i}: {left} vs {expected}"
            );
            assert_eq!(left, -right);
        }
        pcm.stop();
        drop(first);
        let second = pcm.sink();
        second.append(stereo(SamplesBuffer::new(1, RATE, vec![0.25f32; STEADY])));
        pcm.run(true);
        wait_for(PREROLL);
        assert_eq!(take(&pcm, PREROLL).unwrap(), vec![[0.25; 2]; PREROLL]);
        pcm.close();
    }

    #[test]
    fn paused_rodio_seek_needs_no_render_callback() {
        let pcm = Pcm::new(std::iter::empty()).unwrap();
        let sink = pcm.sink();
        sink.pause();
        sink.append(stereo(rodio::buffer::SamplesBuffer::new(
            2,
            48000,
            vec![0.5f32; 192000],
        )));
        let (done, wait) = mpsc::channel();
        pcm.seek(true);
        std::thread::spawn(move || {
            done.send(sink.try_seek(Duration::from_millis(500)).is_ok())
                .unwrap();
        });
        let result = wait.recv_timeout(Duration::from_secs(2));
        pcm.seek(false);
        pcm.close();
        assert_eq!(result, Ok(true));
    }
}
