//! Volatile counters only. No audio, track names, disk writes or UI timers.
use std::{
    sync::{
        OnceLock,
        atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

fn elapsed_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub(crate) static HEALTH: Health = Health::new();

pub(crate) struct Health {
    readers_waiting: AtomicU32,
    starved_input: AtomicU32,
    starved_other: AtomicU32,
    engine_stops: AtomicU32,
    transition_until: AtomicU64,
    transition_gaps: AtomicU32,
    interruptions: AtomicU32,
    resumes: AtomicU32,
    remote_plays: AtomicU32,
    remote_pauses: AtomicU32,
    reduced: AtomicU32,
    source_ms: AtomicU64,
    output_ms: AtomicU64,
    source_failures: AtomicU32,
    output_failures: AtomicU32,
}

impl Health {
    const fn new() -> Self {
        Self {
            readers_waiting: AtomicU32::new(0),
            starved_input: AtomicU32::new(0),
            starved_other: AtomicU32::new(0),
            engine_stops: AtomicU32::new(0),
            transition_until: AtomicU64::new(0),
            transition_gaps: AtomicU32::new(0),
            interruptions: AtomicU32::new(0),
            resumes: AtomicU32::new(0),
            remote_plays: AtomicU32::new(0),
            remote_pauses: AtomicU32::new(0),
            reduced: AtomicU32::new(0),
            source_ms: AtomicU64::new(0),
            output_ms: AtomicU64::new(0),
            source_failures: AtomicU32::new(0),
            output_failures: AtomicU32::new(0),
        }
    }

    pub fn transition(&self) {
        self.transition_until.store(elapsed_ms() + 3000, Relaxed);
    }

    pub fn changing_scene(&self) -> bool {
        let until = self.transition_until.load(Relaxed);
        until != 0 && elapsed_ms() < until
    }

    pub fn waiting(&self) -> Waiting<'_> {
        self.readers_waiting.fetch_add(1, Relaxed);
        Waiting(self)
    }

    /// Called once per run of missing output, never for initial pre-roll.
    pub fn underrun(&self) {
        let counter = if self.readers_waiting.load(Relaxed) > 0 {
            &self.starved_input
        } else {
            &self.starved_other
        };
        counter.fetch_add(1, Relaxed);
        if self.changing_scene() {
            self.transition_gaps.fetch_add(1, Relaxed);
        }
    }

    pub fn input_gaps(&self) -> u32 {
        self.starved_input.load(Relaxed)
    }

    pub fn engine_stopped(&self) {
        self.engine_stops.fetch_add(1, Relaxed);
    }

    pub fn interrupted(&self) {
        self.interruptions.fetch_add(1, Relaxed);
    }

    pub fn resumed(&self) {
        self.resumes.fetch_add(1, Relaxed);
    }

    pub fn remote(&self, play: bool) {
        let counter = if play {
            &self.remote_plays
        } else {
            &self.remote_pauses
        };
        counter.fetch_add(1, Relaxed);
    }

    pub fn opening(&self, reduced: bool) {
        self.reduced.store(u32::from(reduced), Relaxed);
        self.source_ms.store(0, Relaxed);
        self.output_ms.store(0, Relaxed);
    }

    pub fn source_ready(&self, elapsed: Duration) {
        self.source_ms.store(elapsed.as_millis() as u64, Relaxed);
    }

    pub fn output_ready(&self, elapsed: Duration) {
        self.output_ms.store(elapsed.as_millis() as u64, Relaxed);
    }

    pub fn source_failed(&self) {
        self.source_failures.fetch_add(1, Relaxed);
    }

    pub fn output_failed(&self) {
        self.output_failures.fetch_add(1, Relaxed);
    }

    pub fn summary(&self) -> String {
        format!(
            "最近点歌 · {}\n取歌 {} ms · 输出 {} ms\n累计失败 · 取歌 {} 输出 {}\n等待数据时缺音  {}\n其他缓冲耗尽  {}\n其中切换后 3 秒内  {}\n音频引擎意外停止  {}\n系统中断 {} · 自动续播 {}\n遥控暂停 {} · 播放 {}",
            if self.reduced.load(Relaxed) != 0 { "低电量模式" } else { "普通模式" },
            self.source_ms.load(Relaxed),
            self.output_ms.load(Relaxed),
            self.source_failures.load(Relaxed),
            self.output_failures.load(Relaxed),
            self.starved_input.load(Relaxed),
            self.starved_other.load(Relaxed),
            self.transition_gaps.load(Relaxed),
            self.engine_stops.load(Relaxed),
            self.interruptions.load(Relaxed),
            self.resumes.load(Relaxed),
            self.remote_pauses.load(Relaxed),
            self.remote_plays.load(Relaxed),
        )
    }
}

pub(crate) struct Waiting<'a>(&'a Health);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.readers_waiting.fetch_sub(1, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_health_only_classifies_an_underrun_during_an_actual_read_wait() {
        let health = Health::new();
        {
            let _arrived_before_deadline = health.waiting();
        }
        assert_eq!(health.starved_input.load(Relaxed), 0);
        {
            let _waiting = health.waiting();
            health.underrun();
        }
        health.underrun();
        assert!(!health.changing_scene());
        health.transition();
        health.underrun();
        health.engine_stopped();
        assert_eq!(health.starved_input.load(Relaxed), 1);
        assert_eq!(health.starved_other.load(Relaxed), 2);
        assert_eq!(health.engine_stops.load(Relaxed), 1);
        assert_eq!(health.transition_gaps.load(Relaxed), 1);
        assert!(health.summary().contains("3 秒内  1"));
        health.interrupted();
        health.resumed();
        health.remote(false);
        health.remote(true);
        assert!(health.summary().contains("系统中断 1 · 自动续播 1"));
        assert!(health.summary().contains("遥控暂停 1 · 播放 1"));
        health.opening(true);
        health.source_ready(Duration::from_millis(125));
        health.output_ready(Duration::from_millis(700));
        health.source_failed();
        health.output_failed();
        assert!(health.summary().contains("低电量模式\n取歌 125 ms · 输出 700 ms\n累计失败 · 取歌 1 输出 1"));
    }
}
