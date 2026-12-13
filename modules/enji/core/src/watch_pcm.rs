//! Keep HTTP waits, codec work and rodio's seek acknowledgement off the
//! AVAudioSourceNode callback. Stereo float samples, 20 ms blocks at 48 kHz.
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::Duration,
};

const BLOCK: usize = 960 * 2;
const CAPACITY: usize = 6 * BLOCK;
const PREROLL: usize = 3 * BLOCK;

#[derive(Default)]
struct State {
    samples: VecDeque<f32>,
    running: bool,
    seeking: bool,
    closed: bool,
    epoch: u64,
}

// The audio callback can consume its own reserve while the decoder is
// publishing a block. The decoder never needs this lock.
#[derive(Default)]
struct Render {
    samples: VecDeque<f32>,
    primed: bool,
}

#[derive(Default)]
pub(crate) struct Pcm {
    render: Mutex<Render>,
    state: Mutex<State>,
    changed: Condvar,
}

impl Pcm {
    pub fn new(
        mut source: impl Iterator<Item = f32> + Send + 'static,
    ) -> Result<Arc<Self>, String> {
        let pcm = Arc::new(Self::default());
        pcm.lock().samples.reserve(CAPACITY);
        pcm.render.lock().unwrap().samples.reserve(2 * CAPACITY);
        let worker = Arc::clone(&pcm);
        std::thread::Builder::new()
            .name("enji-pcm".into())
            .spawn(move || {
                let mut block = [0.0; BLOCK];
                let mut state = worker.lock();
                loop {
                    while !state.closed
                        && !state.seeking
                        && (!state.running || state.samples.len() > CAPACITY - BLOCK)
                    {
                        state = worker
                            .changed
                            .wait(state)
                            .unwrap_or_else(|e| e.into_inner());
                    }
                    if state.closed {
                        return;
                    }
                    let epoch = state.epoch;
                    drop(state);
                    // Never hold the shared lock across decoder or network calls.
                    for sample in &mut block {
                        *sample = source.next().unwrap_or(0.0);
                    }
                    state = worker.lock();
                    if state.seeking {
                        // Drive rodio even with stopped hardware. A seek is acknowledged
                        // by periodic_access inside the source, not by the audio device.
                        state = worker
                            .changed
                            .wait_timeout(state, Duration::from_millis(3))
                            .unwrap_or_else(|e| e.into_inner())
                            .0;
                    } else if state.running && state.epoch == epoch {
                        state.samples.extend(block);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(pcm)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn update(&self, f: impl FnOnce(&mut State)) {
        let mut render = self.render.lock().unwrap_or_else(|e| e.into_inner());
        let mut state = self.lock();
        f(&mut state);
        state.epoch = state.epoch.wrapping_add(1);
        state.samples.clear();
        render.samples.clear();
        render.primed = false;
        self.changed.notify_one();
    }

    pub fn run(&self, on: bool) {
        self.update(|s| s.running = on);
    }

    pub fn seek(&self, on: bool) {
        self.update(|s| s.seeking = on);
    }

    pub fn close(&self) {
        self.update(|s| s.closed = true);
    }

    /// A song may have left the decoder but still have a short audible tail.
    pub fn has_audio(&self) -> bool {
        let render = self.render.lock().unwrap_or_else(|e| e.into_inner());
        render.samples.iter().any(|&sample| sample != 0.0)
            || self.lock().samples.iter().any(|&sample| sample != 0.0)
    }

    pub fn read(&self, frames: usize) -> Option<Frames<'_>> {
        let mut state = self.render.try_lock().ok()?;
        let needed = frames.saturating_mul(2).min(CAPACITY - BLOCK);
        if (state.samples.len() <= PREROLL || state.samples.len() < needed)
            && let Ok(mut decoder) = self.state.try_lock()
            && !decoder.samples.is_empty()
        {
            state.samples.append(&mut decoder.samples);
            self.changed.notify_one();
        }
        // After an underrun, let the decoder get ahead again instead of
        // alternating fragments of sound and silence on each callback.
        if state.samples.len() < needed || (!state.primed && state.samples.len() < PREROLL) {
            state.primed = false;
            return None;
        }
        state.primed = true;
        Some(Frames { state })
    }
}

pub(crate) struct Frames<'a> {
    state: MutexGuard<'a, Render>,
}

impl Iterator for Frames<'_> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        self.state.samples.pop_front()
    }
}

impl Drop for Frames<'_> {
    fn drop(&mut self) {
        if self.state.samples.is_empty() {
            self.state.primed = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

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
        assert!(pcm.read(512).is_none());
        pcm.run(false);
        pcm.close();
        resume.send(()).unwrap();
    }

    #[test]
    fn underrun_reprimes_and_seek_discards_old_audio() {
        let pcm = Pcm::default();
        pcm.lock().samples.extend([0.5; PREROLL - 2]);
        assert!(pcm.read(512).is_none());
        pcm.lock().samples.extend([0.5; 2]);
        assert_eq!(pcm.read(1).unwrap().take(PREROLL - 2).count(), PREROLL - 2);
        assert!(pcm.read(512).is_none());
        assert!(pcm.read(1).is_none());
        pcm.lock().samples.extend([0.2; PREROLL]);
        assert_eq!(pcm.read(1).unwrap().next(), Some(0.5));
        assert!(pcm.has_audio());
        pcm.seek(true);
        assert!(!pcm.has_audio());
        pcm.seek(false);
        assert!(pcm.read(1).is_none());
    }

    #[test]
    fn watch_audio_continues_while_decoder_is_publishing() {
        let pcm = Pcm::default();
        pcm.lock().samples.extend((0..CAPACITY).map(|i| i as f32));
        assert_eq!(pcm.read(1).unwrap().next(), Some(0.0));
        {
            let _busy = pcm.lock();
            let mut frames = pcm.read(512).unwrap();
            for i in 1..=CAPACITY - BLOCK {
                assert_eq!(frames.next(), Some(i as f32));
            }
        }
        pcm.lock().samples.extend([0.5; BLOCK]);
        let mut frames = pcm.read(512).unwrap();
        assert_eq!(frames.nth(BLOCK - 2), Some((CAPACITY - 1) as f32));
        assert_eq!(frames.next(), Some(0.5));
    }

    #[test]
    fn paused_rodio_seek_needs_no_render_callback() {
        let (controller, source) = rodio::dynamic_mixer::mixer::<f32>(2, 48000);
        let (sink, queue) = rodio::Sink::new_idle();
        controller.add(queue);
        sink.pause();
        sink.append(rodio::buffer::SamplesBuffer::new(
            2,
            48000,
            vec![0.5f32; 192000],
        ));
        let pcm = Pcm::new(source).unwrap();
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
