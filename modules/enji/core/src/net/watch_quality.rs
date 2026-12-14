//! Passive throughput estimates, in bytes per second. Never probe the network
//! or restart an active song to raise quality.
use enji_protocol::enji::Quality;
use std::time::{Duration, Instant};

const LOSSLESS_UP: u64 = 500_000;
const LOSSLESS_DOWN: u64 = 300_000;
const HIRES_UP: u64 = 1_500_000;
const HIRES_DOWN: u64 = 900_000;

#[derive(Default)]
pub(super) struct Link {
    latest: Option<(Instant, Quality)>,
}

impl Link {
    pub(super) fn tier(&self) -> Quality {
        self.latest
            .as_ref()
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(900))
            .map_or(Quality::Exhigh, |(_, tier)| tier.clone())
    }

    /// One step up per complete transfer. Leave a margin between upgrade and
    /// downgrade thresholds. A broken transfer immediately resets to Exhigh.
    pub(super) fn observe(&mut self, rate: u64) {
        use Quality::*;
        let next = match self.tier() {
            _ if rate < LOSSLESS_DOWN => Exhigh,
            Hires if rate >= HIRES_DOWN => Hires,
            Lossless if rate >= HIRES_UP => Hires,
            Hires | Lossless => Lossless,
            _ if rate >= LOSSLESS_UP => Lossless,
            _ => Exhigh,
        };
        self.latest = Some((Instant::now(), next));
    }
}

/// Measure only actual downloading time, excluding the intentional suspension
/// of the next song. Tiny files and previews cannot establish a usable rate.
pub(super) fn sample(bytes: u64, elapsed: Duration, interrupted: bool) -> Option<u64> {
    if interrupted {
        return Some(0);
    }
    if bytes < 512 * 1024 || elapsed.is_zero() {
        return None;
    }
    Some((bytes as f64 / elapsed.as_secs_f64()) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Quality::*;

    #[test]
    fn watch_quality_rises_gradually_holds_near_threshold_and_resets_on_stall() {
        let mut link = Link::default();
        assert_eq!(link.tier(), Exhigh);
        for (rate, expected) in [
            (80_000, Exhigh),
            (1_900_000, Lossless),
            (1_600_000, Hires),
            (1_080_000, Hires),
            (800_000, Lossless),
            (350_000, Lossless),
            (270_000, Exhigh),
            (3_000_000, Lossless),
            (3_000_000, Hires),
            (0, Exhigh),
        ] {
            link.observe(rate);
            assert_eq!(link.tier(), expected);
        }
        link.latest = Some((
            Instant::now()
                .checked_sub(Duration::from_secs(901))
                .unwrap(),
            Hires,
        ));
        assert_eq!(link.tier(), Exhigh);
    }

    #[test]
    fn watch_rate_ignores_tiny_samples_and_marks_recovered_transfers() {
        assert_eq!(sample(10, Duration::from_secs(1), false), None);
        assert_eq!(sample(2_000_000, Duration::ZERO, false), None);
        assert_eq!(
            sample(2_000_000, Duration::from_secs(2), false),
            Some(1_000_000)
        );
        assert_eq!(sample(2_000_000, Duration::from_secs(2), true), Some(0));
    }
}
