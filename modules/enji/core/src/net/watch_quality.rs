//! Passive throughput estimates, in bytes per second. Never probe the network
//! or restart an active song to raise quality.
use enji_protocol::enji::Quality;
use std::time::{Duration, Instant};

const LOSSLESS_UP: u64 = 500_000;
const LOSSLESS_DOWN: u64 = 300_000;
const HIRES_UP: u64 = 1_500_000;
const HIRES_DOWN: u64 = 900_000;
const FRESH: Duration = Duration::from_secs(8 * 60);

#[derive(Default)]
pub(super) struct Link {
    latest: Option<(Instant, Quality)>,
    qualifying: bool,
}

impl Link {
    pub(super) fn tier(&self) -> Quality {
        self.latest
            .as_ref()
            .filter(|(at, _)| at.elapsed() < FRESH)
            .map_or(Quality::Exhigh, |(_, tier)| tier.clone())
    }

    /// Require two consecutive qualifying downloads per upgrade. A single
    /// bad transfer lowers the next request without interrupting this song.
    pub(super) fn observe(&mut self, rate: u64) {
        use Quality::*;
        let current = self.tier();
        let consecutive = std::mem::take(&mut self.qualifying)
            && self
                .latest
                .as_ref()
                .is_some_and(|(at, _)| at.elapsed() < FRESH);
        let next = match current {
            _ if rate < LOSSLESS_DOWN => Exhigh,
            Hires if rate < HIRES_DOWN => Lossless,
            Exhigh if rate >= LOSSLESS_UP => {
                self.qualifying = !consecutive;
                if consecutive { Lossless } else { Exhigh }
            }
            Lossless if rate >= HIRES_UP => {
                self.qualifying = !consecutive;
                if consecutive { Hires } else { Lossless }
            }
            other => other,
        };
        self.latest = Some((Instant::now(), next));
    }
}

fn limit(tier: Quality, charge: f32) -> Quality {
    if !(0.0..=1.0).contains(&charge) {
        return tier;
    }
    if charge <= 0.20 {
        Quality::Exhigh
    } else if charge <= 0.40 && tier == Quality::Hires {
        Quality::Lossless
    } else {
        tier
    }
}

/// Called only after a cache miss. Read the battery once on the main queue,
/// restoring the previous monitoring state. Never poll or block the audio thread.
pub(super) async fn for_download(tier: Quality, automatic: bool) -> Quality {
    if !automatic || !matches!(tier, Quality::Hires | Quality::Lossless) {
        return tier;
    }
    #[cfg(target_os = "watchos")]
    {
        use objc2::{
            msg_send,
            rc::Retained,
            runtime::{AnyClass, AnyObject, Bool},
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        dispatch2::DispatchQueue::main().exec_async(move || {
            if tx.is_closed() {
                return;
            }
            let Some(class) = AnyClass::get(c"WKInterfaceDevice") else {
                return;
            };
            // WatchKit is linked by watch_audio. All four selectors are
            // available on the deployment target (watchOS 11).
            unsafe {
                let device: Retained<AnyObject> = msg_send![class, currentDevice];
                let enabled: Bool = msg_send![&*device, isBatteryMonitoringEnabled];
                if !enabled.as_bool() {
                    let _: () = msg_send![&*device, setBatteryMonitoringEnabled: Bool::YES];
                }
                let charge: f32 = msg_send![&*device, batteryLevel];
                if !enabled.as_bool() {
                    let _: () = msg_send![&*device, setBatteryMonitoringEnabled: Bool::NO];
                }
                let _ = tx.send(charge);
            }
        });
        if let Ok(Ok(charge)) = tokio::time::timeout(Duration::from_millis(100), rx).await {
            return limit(tier, charge);
        }
    }
    tier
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
            (1_900_000, Exhigh),
            (350_000, Exhigh),
            (1_900_000, Exhigh),
            (1_600_000, Lossless),
            (1_600_000, Lossless),
            (1_600_000, Hires),
            (1_080_000, Hires),
            (800_000, Lossless),
            (350_000, Lossless),
            (270_000, Exhigh),
            (3_000_000, Exhigh),
            (3_000_000, Lossless),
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
    fn watch_stale_sample_cannot_qualify_for_an_upgrade() {
        let mut link = Link::default();
        link.observe(2_000_000);
        link.latest.as_mut().unwrap().0 = Instant::now() - FRESH;
        link.observe(2_000_000);
        assert_eq!(link.tier(), Exhigh);
        link.observe(2_000_000);
        assert_eq!(link.tier(), Lossless);
    }

    #[test]
    fn watch_battery_only_caps_the_network_recommendation() {
        for q in [Exhigh, Lossless, Hires] {
            for level in [-1.0, f32::NAN, 1.1, 0.41, 1.0] {
                assert_eq!(limit(q.clone(), level), q);
            }
            assert_eq!(limit(q.clone(), 0.20), Exhigh);
        }
        assert_eq!(limit(Hires, 0.21), Lossless);
        assert_eq!(limit(Hires, 0.40), Lossless);
        assert_eq!(limit(Exhigh, 0.40), Exhigh);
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
