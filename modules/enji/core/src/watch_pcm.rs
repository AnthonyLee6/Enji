//! Keep HTTP waits, codec work and rodio's seek acknowledgement off the
//! AVAudioSourceNode callback. Stereo float samples, 3 x 20 ms at 48 kHz.
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::Duration,
};

const BLOCK: usize = 960 * 2;

#[derive(Default)]
struct State {
    samples: VecDeque<f32>,
    running: bool,
    seeking: bool,
    closed: bool,
    epoch: u64,
}

#[derive(Default)]
pub(crate) struct Pcm {
    state: Mutex<State>,
    changed: Condvar,
}

impl Pcm {
    pub fn new(
        mut source: impl Iterator<Item = f32> + Send + 'static,
    ) -> Result<Arc<Self>, String> {
        let pcm = Arc::new(Self::default());
        pcm.lock().samples.reserve(3 * BLOCK);
        let worker = Arc::clone(&pcm);
        std::thread::Builder::new()
            .name("enji-pcm".into())
            .spawn(move || {
                let mut block = [0.0; BLOCK];
                let mut state = worker.lock();
                loop {
                    while !state.closed
                        && !state.seeking
                        && (!state.running || state.samples.len() > 2 * BLOCK)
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
        let mut state = self.lock();
        f(&mut state);
        state.epoch = state.epoch.wrapping_add(1);
        state.samples.clear();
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

    pub fn read(&self) -> Option<Frames<'_>> {
        let state = self.state.try_lock().ok()?;
        Some(Frames {
            state,
            changed: &self.changed,
        })
    }
}

pub(crate) struct Frames<'a> {
    state: MutexGuard<'a, State>,
    changed: &'a Condvar,
}

impl Iterator for Frames<'_> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        self.state.samples.pop_front()
    }
}

impl Drop for Frames<'_> {
    fn drop(&mut self) {
        if self.state.samples.len() <= 2 * BLOCK {
            self.changed.notify_one();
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
        assert_eq!(pcm.read().unwrap().next(), None);
        pcm.run(false);
        pcm.close();
        resume.send(()).unwrap();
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
