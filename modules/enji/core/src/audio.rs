//! Playback on a thread of its own, which owns the audio output. A song
//! plays while it downloads: reading waits for the bytes not here yet. The
//! thread reports where the song is and when it has ended.

#[path = "loudness.rs"]
pub(crate) mod loudness;

use crate::beats::{Beat, Beats};
#[cfg(target_os = "android")]
use crate::android_audio;
#[cfg(target_os = "ios")]
use crate::ios_audio::Output;
#[cfg(target_os = "tvos")]
use crate::tv_audio::Output;
#[cfg(target_os = "android")]
use crate::usb_audio::{Exclusive, Plugged};
#[cfg(target_os = "watchos")]
use crate::watch_audio::Output;
use rodio::{Sink, Source};
use symphonia::core::{
    audio::{Layout, SampleBuffer, SignalSpec},
    codecs::{CodecParameters, Decoder as Codec, DecoderOptions},
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
    probe::Hint,
    units::Time,
};
use std::{
    io::{Read, Seek, SeekFrom},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

/// How often a USB DAC is looked for, while one is wanted.
const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// How loud the music being played is: the RMS of the samples decoded
/// last, from 0 to about 1, and of their low end (below about 150 Hz,
/// where the drums are). Kept as the bits of an `f32`, read by plugins.
static LEVEL: AtomicU32 = AtomicU32::new(0);
static BASS: AtomicU32 = AtomicU32::new(0);

/// Whether anything listens for the beat: finding it takes some work.
static FOLLOW_BEAT: AtomicBool = AtomicBool::new(false);
/// Beats told so far, and the last one's strength and tempo as the bits of
/// an `f32`.
static BEATS: AtomicU32 = AtomicU32::new(0);
static BEAT_STRENGTH: AtomicU32 = AtomicU32::new(0);
static BEAT_BPM: AtomicU32 = AtomicU32::new(0);
/// How long before the beat lands it is told: for a pulse to rise to its
/// peak on the beat, after the way through a plugin to the screen.
const BEAT_LEAD: f64 = 0.12;

/// Find the beat of what plays, or stop.
pub fn follow_beat(on: bool) {
    FOLLOW_BEAT.store(on, Ordering::Relaxed);
}

/// How many beats were told so far, and the last one.
pub fn beat() -> (u32, Beat) {
    let beat = Beat {
        strength: f32::from_bits(BEAT_STRENGTH.load(Ordering::Relaxed)),
        bpm: f32::from_bits(BEAT_BPM.load(Ordering::Relaxed)),
    };
    (BEATS.load(Ordering::Relaxed), beat)
}

/// The loudness of the music being played and of its low end, before the
/// volume.
pub fn levels() -> (f32, f32) {
    (f32::from_bits(LEVEL.load(Ordering::Relaxed)), f32::from_bits(BASS.load(Ordering::Relaxed)))
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod desktop {
    use super::Command;
    use rodio::{
        cpal::{
            self,
            traits::{DeviceTrait, HostTrait, StreamTrait},
            FromSample, SampleFormat, SampleRate, SizedSample, Stream, SupportedStreamConfig,
        },
        dynamic_mixer::{self, DynamicMixer, DynamicMixerController},
        Sink,
    };
    use std::{
        sync::{
            atomic::{AtomicBool, AtomicU64, Ordering},
            mpsc, Arc, Mutex,
        },
        time::{Duration, Instant},
    };

    /// Shared flags updated from `bern::audio_output::subscribe`'s callback thread.
    pub(super) struct RouteEvents {
        pub(super) default_changed: AtomicBool,
        pub(super) list_changed: AtomicBool,
        pub(super) last_default_name: Mutex<Option<String>>,
        pub(super) callback_generation: AtomicU64,
    }

    impl RouteEvents {
        pub(super) fn new(initial_generation: u64) -> Self {
            Self {
                default_changed: AtomicBool::new(false),
                list_changed: AtomicBool::new(false),
                last_default_name: Mutex::new(None),
                callback_generation: AtomicU64::new(initial_generation),
            }
        }
    }

    /// A self-managed desktop `cpal` output stream feeding a `rodio` mixer.
    /// Unlike `rodio::OutputStream::try_default()`, stream errors are captured
    /// and reported immediately to the audio thread for automatic recovery.
    pub(super) struct Shared {
        controller: Arc<DynamicMixerController<f32>>,
        active: Arc<AtomicBool>,
        broken: Arc<AtomicBool>,
        muted: Arc<AtomicBool>,
        seeking: Arc<AtomicBool>,
        device_name: Option<String>,
        channels: u16,
        sample_rate: u32,
        sample_format: SampleFormat,
        opened_at: Instant,
        from_recovery: bool,
        stream: Option<Stream>,
    }

    impl Drop for Shared {
        fn drop(&mut self) {
            // Mark inactive before closing the OS stream so any late error
            // callback triggered by teardown cannot spuriously wake the loop.
            self.active.store(false, Ordering::Release);
            self.stream.take();
        }
    }

    impl Shared {
        pub(super) fn open(wake: mpsc::Sender<Command>, from_recovery: bool) -> Result<Self, String> {
            let device = cpal::default_host()
                .default_output_device()
                .ok_or_else(|| "没有可用的音频输出设备".to_string())?;
            let device_name = device.name().ok();
            let default_config = device
                .default_output_config()
                .map_err(|e| format!("无法获取默认音频输出配置：{e}"))?;

            match open_with_format(&device, default_config, device_name.clone(), wake.clone(), from_recovery) {
                Ok(shared) => Ok(shared),
                Err(original_err) => {
                    let candidates = supported_output_formats(&device).map_err(|_| original_err.clone())?;
                    for format in candidates {
                        if let Ok(shared) = open_with_format(&device, format, device_name.clone(), wake.clone(), from_recovery) {
                            return Ok(shared);
                        }
                    }
                    Err(original_err)
                }
            }
        }

        pub(super) fn sink(&self) -> Sink {
            let (sink, queue) = Sink::new_idle();
            self.controller.add(queue);
            sink
        }

        pub(super) fn is_broken(&self) -> bool {
            self.broken.load(Ordering::Acquire)
        }

        pub(super) fn set_muted(&self, on: bool) {
            self.muted.store(on, Ordering::Release);
        }

        pub(super) fn set_seeking(&self, on: bool) {
            self.seeking.store(on, Ordering::Release);
        }

        pub(super) fn matches_recovered_default(&self, reported_name: Option<&str>) -> bool {
            if !self.from_recovery || self.opened_at.elapsed() > Duration::from_secs(2) {
                return false;
            }
            let Some(reported_name) = reported_name else {
                // Linux PulseAudio/PipeWire does not populate a friendly device
                // name and cpal often reports `"default"`; always rebuild there.
                return false;
            };
            if self.device_name.as_deref() != Some(reported_name) {
                return false;
            }
            let Some(device) = cpal::default_host().default_output_device() else {
                return false;
            };
            if device.name().ok().as_deref() != Some(reported_name) {
                return false;
            }
            match device.default_output_config() {
                Ok(config) => {
                    config.channels() == self.channels
                        && config.sample_rate().0 == self.sample_rate
                        && config.sample_format() == self.sample_format
                }
                Err(_) => false,
            }
        }
    }

    pub(super) fn has_default_output_device() -> bool {
        cpal::default_host().default_output_device().is_some()
    }

    struct StreamSharedState {
        mixer: Arc<Mutex<Option<DynamicMixer<f32>>>>,
        active: Arc<AtomicBool>,
        broken: Arc<AtomicBool>,
        muted: Arc<AtomicBool>,
        seeking: Arc<AtomicBool>,
        wake: mpsc::Sender<Command>,
        seek_drain_samples: usize,
    }

    fn build_typed_stream<T>(
        device: &cpal::Device,
        config: &cpal::StreamConfig,
        state: StreamSharedState,
    ) -> Result<Stream, cpal::BuildStreamError>
    where
        T: SizedSample + FromSample<f32>,
    {
        let mixer_data = Arc::clone(&state.mixer);
        let broken_data = Arc::clone(&state.broken);
        let muted_data = Arc::clone(&state.muted);

        let mixer_err = state.mixer;
        let active_err = state.active;
        let broken_err = state.broken;
        let seeking_err = state.seeking;
        let wake_err = state.wake;
        let seek_drain_samples = state.seek_drain_samples;

        device.build_output_stream::<T, _, _>(
            config,
            move |data, _| {
                if broken_data.load(Ordering::Acquire) {
                    data.fill(T::EQUILIBRIUM);
                    if let Ok(mut guard) = mixer_data.try_lock() {
                        guard.take();
                    }
                    return;
                }
                let muted = muted_data.load(Ordering::Acquire);
                if let Ok(mut guard) = mixer_data.try_lock() {
                    if let Some(rx) = guard.as_mut() {
                        for sample in data.iter_mut() {
                            let next = rx.next();
                            *sample = if muted {
                                T::EQUILIBRIUM
                            } else {
                                match next {
                                    Some(value) if value.is_finite() => {
                                        <T as cpal::Sample>::from_sample(value)
                                    }
                                    _ => T::EQUILIBRIUM,
                                }
                            };
                        }
                    } else {
                        data.fill(T::EQUILIBRIUM);
                    }
                } else {
                    data.fill(T::EQUILIBRIUM);
                }
            },
            move |err| {
                if !active_err.load(Ordering::Acquire) {
                    return;
                }
                if !broken_err.swap(true, Ordering::AcqRel) {
                    eprintln!("enji-audio: output stream error: {err}");
                    if seeking_err.load(Ordering::Acquire)
                        && let Ok(mut guard) = mixer_err.try_lock()
                    {
                        if let Some(rx) = guard.as_mut() {
                            for _ in 0..seek_drain_samples {
                                if !seeking_err.load(Ordering::Acquire) {
                                    break;
                                }
                                let _ = rx.next();
                            }
                        }
                        guard.take();
                    }
                    let _ = wake_err.send(Command::RouteChanged);
                }
            },
            None,
        )
    }

    fn open_with_format(
        device: &cpal::Device,
        format: SupportedStreamConfig,
        device_name: Option<String>,
        wake: mpsc::Sender<Command>,
        from_recovery: bool,
    ) -> Result<Shared, String> {
        let channels = format.channels();
        let sample_rate = format.sample_rate().0;
        let sample_format = format.sample_format();
        let config = format.config();

        let (controller, mixer_rx) = dynamic_mixer::mixer::<f32>(channels, sample_rate);
        let active = Arc::new(AtomicBool::new(true));
        let broken = Arc::new(AtomicBool::new(false));
        let muted = Arc::new(AtomicBool::new(false));
        let seeking = Arc::new(AtomicBool::new(false));
        let seek_drain_samples = ((sample_rate / 100).max(1) as usize)
            .saturating_mul(usize::from(channels.max(1)))
            .max(64);
        let state = StreamSharedState {
            mixer: Arc::new(Mutex::new(Some(mixer_rx))),
            active: Arc::clone(&active),
            broken: Arc::clone(&broken),
            muted: Arc::clone(&muted),
            seeking: Arc::clone(&seeking),
            wake,
            seek_drain_samples,
        };

        let stream = match sample_format {
            SampleFormat::F32 => build_typed_stream::<f32>(device, &config, state),
            SampleFormat::F64 => build_typed_stream::<f64>(device, &config, state),
            SampleFormat::I8 => build_typed_stream::<i8>(device, &config, state),
            SampleFormat::I16 => build_typed_stream::<i16>(device, &config, state),
            SampleFormat::I32 => build_typed_stream::<i32>(device, &config, state),
            SampleFormat::I64 => build_typed_stream::<i64>(device, &config, state),
            SampleFormat::U8 => build_typed_stream::<u8>(device, &config, state),
            SampleFormat::U16 => build_typed_stream::<u16>(device, &config, state),
            SampleFormat::U32 => build_typed_stream::<u32>(device, &config, state),
            SampleFormat::U64 => build_typed_stream::<u64>(device, &config, state),
            _ => return Err("不支持的音频输出样本格式".to_string()),
        }
        .map_err(|e| format!("无法创建音频输出流：{e}"))?;

        stream
            .play()
            .map_err(|e| format!("无法启动音频输出流：{e}"))?;

        Ok(Shared {
            controller,
            active,
            broken,
            muted,
            seeking,
            device_name,
            channels,
            sample_rate,
            sample_format,
            opened_at: Instant::now(),
            from_recovery,
            stream: Some(stream),
        })
    }

    fn supported_output_formats(
        device: &cpal::Device,
    ) -> Result<Vec<SupportedStreamConfig>, cpal::SupportedStreamConfigsError> {
        const HZ_44100: SampleRate = SampleRate(44_100);
        let mut supported: Vec<_> = device.supported_output_configs()?.collect();
        supported.sort_by(|a, b| b.cmp_default_heuristics(a));
        let mut formats = Vec::new();
        for range in supported {
            let max_rate = range.max_sample_rate();
            let min_rate = range.min_sample_rate();
            formats.push(range.with_max_sample_rate());
            if HZ_44100 < max_rate && HZ_44100 > min_rate {
                formats.push(range.with_sample_rate(HZ_44100));
            }
            if min_rate != max_rate {
                formats.push(range.with_sample_rate(min_rate));
            }
        }
        Ok(formats)
    }
}

/// The system's audio output on desktop platforms (macOS / Windows / Linux),
/// following system default device switches and recovering from disconnects.
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
struct Output {
    shared: Option<desktop::Shared>,
    wake: mpsc::Sender<Command>,
    events: Arc<desktop::RouteEvents>,
    _subscription: bern::audio_output::Subscription,
    seen_generation: u64,
    pending_generation: Option<u64>,
    missing: bool,
    recover_next: bool,
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
impl Output {
    fn open_desktop(wake: mpsc::Sender<Command>) -> Self {
        let initial_gen = bern::audio_output::generation();
        let events = Arc::new(desktop::RouteEvents::new(initial_gen));
        let events_cb = Arc::clone(&events);
        let wake_cb = wake.clone();
        let subscription = bern::audio_output::subscribe(move |change| {
            match change.reason {
                bern::audio_output::ChangeReason::DefaultDeviceChanged => {
                    *events_cb
                        .last_default_name
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = change.device_name.clone();
                    events_cb.default_changed.store(true, Ordering::Release);
                }
                bern::audio_output::ChangeReason::DeviceListChanged => {
                    events_cb.list_changed.store(true, Ordering::Release);
                }
            }
            events_cb
                .callback_generation
                .store(bern::audio_output::generation(), Ordering::Release);
            let _ = wake_cb.send(Command::RouteChanged);
        });
        let seen_generation = bern::audio_output::generation();
        let shared = desktop::Shared::open(wake.clone(), false).ok();
        let missing = shared.is_none();
        Self {
            shared,
            wake,
            events,
            _subscription: subscription,
            seen_generation,
            pending_generation: None,
            missing,
            recover_next: false,
        }
    }

    fn share(&mut self) -> Result<&desktop::Shared, String> {
        if self.shared.as_ref().is_some_and(desktop::Shared::is_broken) {
            self.shared = None;
        }
        if self.shared.is_none() {
            let from_recovery = std::mem::replace(&mut self.recover_next, false);
            let opened = desktop::Shared::open(self.wake.clone(), from_recovery)?;
            self.shared = Some(opened);
            self.missing = false;
        }
        Ok(self.shared.as_ref().expect("opened above"))
    }

    /// A sink for a song of `rate`.
    fn sink(&mut self, _rate: u32) -> Result<Sink, String> {
        Ok(self.share()?.sink())
    }

    fn moved(&mut self) -> bool {
        let broken = self.is_broken();
        let default_changed = self.events.default_changed.swap(false, Ordering::AcqRel);
        let list_changed = self.events.list_changed.swap(false, Ordering::AcqRel);
        let current_gen = bern::audio_output::generation();
        let cb_gen = self.events.callback_generation.load(Ordering::Acquire);
        let mut fallback_gen_changed = false;
        if current_gen != self.seen_generation {
            if cb_gen >= current_gen {
                self.seen_generation = current_gen;
                self.pending_generation = None;
            } else if self.pending_generation == Some(current_gen) {
                // Generation advanced without our subscriber callback catching
                // up across checks; fall back to rebuilding the route.
                self.seen_generation = current_gen;
                self.pending_generation = None;
                fallback_gen_changed = true;
            } else {
                self.pending_generation = Some(current_gen);
            }
        } else {
            self.pending_generation = None;
        }

        if broken {
            self.recover_next = true;
            return true;
        }

        if default_changed || fallback_gen_changed {
            let reported_name = self
                .events
                .last_default_name
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if default_changed
                && !fallback_gen_changed
                && self
                    .shared
                    .as_ref()
                    .is_some_and(|shared| shared.matches_recovered_default(reported_name.as_deref()))
            {
                return false;
            }
            self.recover_next = false;
            return true;
        }

        // While waiting for an output device after all devices were removed,
        // either a device-list event or the periodic `LOOK_AGAIN` check
        // triggers recovery as soon as a default device reappears.
        if self.shared.is_none() && (list_changed || self.missing) && desktop::has_default_output_device() {
            self.recover_next = true;
            return true;
        }

        false
    }

    fn release(&mut self) {
        self.shared = None;
    }

    fn refresh_before_play(&mut self) {
        let default_changed = self.events.default_changed.swap(false, Ordering::AcqRel);
        self.events.list_changed.store(false, Ordering::Release);
        let current_gen = bern::audio_output::generation();
        if current_gen != self.seen_generation
            && self.events.callback_generation.load(Ordering::Acquire) >= current_gen
        {
            self.seen_generation = current_gen;
            self.pending_generation = None;
        }
        if self.is_broken() || default_changed {
            self.release();
        }
    }

    fn mark_missing(&mut self, missing: bool) {
        self.missing = missing;
    }

    fn is_broken(&self) -> bool {
        self.shared.as_ref().is_some_and(desktop::Shared::is_broken)
    }

    fn set_seeking(&self, on: bool) {
        if let Some(shared) = &self.shared {
            shared.set_seeking(on);
        }
    }

    fn mute(&self, on: bool) {
        if let Some(shared) = &self.shared {
            shared.set_muted(on);
        }
    }

    fn can_suspend_on_output_error(&self) -> bool {
        true
    }
}

/// The system's audio output on non-desktop, non-mobile targets, as rodio plays through it.
#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "android",
    target_os = "ios",
    target_os = "tvos",
    target_os = "watchos"
)))]
struct Shared {
    _stream: rodio::OutputStream,
    handle: rodio::OutputStreamHandle,
}

/// Where a song plays. A DAC of its own leaves no room for the shared
/// output, which would keep it mixing.
#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "ios",
    target_os = "tvos",
    target_os = "watchos"
)))]
struct Output {
    #[cfg(target_os = "android")]
    shared: Option<android_audio::Shared>,
    #[cfg(not(target_os = "android"))]
    shared: Option<Shared>,
    /// A USB DAC is to be used alone.
    #[cfg(target_os = "android")]
    wanted: bool,
    /// The USB output plugged in, while `wanted`.
    #[cfg(target_os = "android")]
    usb: Option<Plugged>,
    #[cfg(target_os = "android")]
    exclusive: Option<Exclusive>,
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "ios",
    target_os = "tvos",
    target_os = "watchos"
)))]
impl Output {
    fn open() -> Result<Output, String> {
        let mut output = Output {
            shared: None,
            #[cfg(target_os = "android")]
            wanted: false,
            #[cfg(target_os = "android")]
            usb: None,
            #[cfg(target_os = "android")]
            exclusive: None,
        };
        output.share()?;
        Ok(output)
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "android",
    target_os = "ios",
    target_os = "tvos",
    target_os = "watchos"
)))]
impl Output {
    /// The shared output, opened if it is not.
    fn share(&mut self) -> Result<&rodio::OutputStreamHandle, String> {
        if self.shared.is_none() {
            let (_stream, handle) = rodio::OutputStream::try_default().map_err(|e| e.to_string())?;
            self.shared = Some(Shared { _stream, handle });
        }
        Ok(&self.shared.as_ref().expect("opened above").handle)
    }

    /// A sink for a song of `rate`.
    fn sink(&mut self, _rate: u32) -> Result<Sink, String> {
        Sink::try_new(self.share()?).map_err(|e| e.to_string())
    }
}

/// Elsewhere no app can have a USB DAC to itself.
#[cfg(not(target_os = "android"))]
impl Output {
    fn set_exclusive(&mut self, _: bool) -> bool {
        false
    }
    fn bit_perfect(&self) -> bool { false }
    fn report(&self, _: &mut Status, _: bool) {}
}

#[cfg(not(any(
    target_os = "android",
    target_os = "macos",
    target_os = "windows",
    target_os = "linux"
)))]
impl Output {
    fn moved(&mut self) -> bool {
        false
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "watchos"
)))]
impl Output {
    fn release(&mut self) {}
    fn refresh_before_play(&mut self) {}
    fn mark_missing(&mut self, _: bool) {}
    fn is_broken(&self) -> bool { false }
    fn set_seeking(&self, _: bool) {}
    fn can_suspend_on_output_error(&self) -> bool { false }
}

#[cfg(target_os = "watchos")]
impl Output {
    fn release(&mut self) {}
    fn refresh_before_play(&mut self) {}
    fn mark_missing(&mut self, _: bool) {}
    fn can_suspend_on_output_error(&self) -> bool { false }
}

#[cfg(not(any(target_os = "android", target_os = "ios", target_os = "watchos")))]
impl Output {
    fn rest(&mut self) {}
    fn wake(&mut self) -> bool { true }
}

#[cfg(not(any(
    target_os = "android",
    target_os = "ios",
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "watchos"
)))]
impl Output {
    fn mute(&self, _: bool) {}
}

#[cfg(target_os = "android")]
impl Output {
    /// The shared output, opened if it is not.
    fn share(&mut self) -> Result<&android_audio::Shared, String> {
        if self.shared.is_none() {
            self.shared = Some(android_audio::Shared::open()?);
        }
        Ok(self.shared.as_ref().expect("opened above"))
    }

    /// A sink for a song of `rate`: on the DAC if it can take that rate.
    fn sink(&mut self, rate: u32) -> Result<Sink, String> {
        if let Some(sink) = self.exclusive_sink(rate) {
            return Ok(sink);
        }
        Ok(self.share()?.sink())
    }

    fn exclusive_sink(&mut self, rate: u32) -> Option<Sink> {
        if self.exclusive.as_ref().is_some_and(|open| open.lost() || open.rate() != rate) {
            self.exclusive = None;
        }
        if self.exclusive.is_none() {
            self.usb = if self.wanted { Plugged::find() } else { None };
            let usb = self.usb.as_ref().filter(|usb| usb.takes(rate))?;
            // While the shared output plays, the DAC keeps mixing.
            self.shared = None;
            self.exclusive = Exclusive::open(usb, rate);
        }
        Some(self.exclusive.as_ref()?.sink())
    }

    /// Whether what plays should move for this.
    fn set_exclusive(&mut self, on: bool) -> bool {
        self.wanted = on;
        self.usb = if on { Plugged::find() } else { None };
        self.exclusive.take().is_some() || self.usb.is_some()
    }

    /// Whether what plays should move: its DAC went, or one came.
    fn moved(&mut self) -> bool {
        if !self.wanted {
            return false;
        }
        let found = Plugged::find();
        let changed = self.usb.as_ref().map(Plugged::id) != found.as_ref().map(Plugged::id);
        self.usb = found;
        let moved = changed || self.exclusive.as_ref().is_some_and(Exclusive::lost);
        if moved {
            self.exclusive = None;
        }
        moved
    }

    fn bit_perfect(&self) -> bool {
        self.exclusive.as_ref().is_some_and(Exclusive::bit_perfect)
    }

    fn rest(&self) {
        self.exclusive.iter().for_each(Exclusive::rest);
        self.shared.iter().for_each(android_audio::Shared::rest);
    }

    fn wake(&self) -> bool {
        if let Some(exclusive) = &self.exclusive {
            return exclusive.wake();
        }
        self.shared.as_ref().is_none_or(android_audio::Shared::wake)
    }

    fn mute(&self, on: bool) {
        self.shared.iter().for_each(|shared| shared.mute(on));
    }

    fn report(&self, status: &mut Status, playing: bool) {
        status.usb_plugged = self.usb.is_some();
        status.usb_refused = playing && self.usb.is_some() && self.exclusive.is_none();
        status.usb_format = self.exclusive.as_ref().map_or_else(String::new, Exclusive::describe);
    }
}

/// Whether this system can give a USB DAC to one app.
pub fn exclusive_available() -> bool {
    #[cfg(target_os = "android")]
    return crate::usb_audio::available();
    #[cfg(not(target_os = "android"))]
    false
}

/// A song as it downloads.
#[derive(Clone)]
pub struct Stream {
    // Already complete files are decoded directly, including seeks on a cache hit.
    cached_path: Option<std::path::PathBuf>,
    #[cfg(any(target_os = "watchos", test))]
    start_bytes: usize,
    inner: Arc<(Mutex<Buffer>, Condvar)>,
}

#[derive(Default, PartialEq)]
enum Receipt {
    #[default]
    Receiving,
    Complete,
    Failed,
}

#[derive(Default)]
struct Buffer {
    // Unique while receiving. Only a successful EOF may publish another Arc,
    // after which the bytes are immutable and need no second song-sized copy.
    data: Arc<Vec<u8>>,
    // Published after successful writes only. If storage fills up, the rest
    // stays in data, following the last completely written chunk.
    file_bytes: u64,
    #[cfg(any(target_os = "watchos", test))]
    file: Option<Arc<std::fs::File>>,
    total: Option<u64>,
    receipt: Receipt,
    /// Another song started: playback readers stop, even for a complete file.
    cancelled: bool,
}

impl Buffer {
    fn received(&self) -> u64 { self.file_bytes + self.data.len() as u64 }
}

impl Stream {
    pub fn new(total: Option<u64>) -> Self {
        // The length may come from an untrusted HTTP header or document provider.
        let reserve = total.unwrap_or(0).min(256 * 1024) as usize;
        let buffer = Buffer { total, data: Arc::new(Vec::with_capacity(reserve)), ..Buffer::default() };
        Self {
            cached_path: None,
            #[cfg(any(target_os = "watchos", test))]
            start_bytes: Self::start_bytes(total, 0.0),
            inner: Arc::new((Mutex::new(buffer), Condvar::new())),
        }
    }

    #[cfg(any(target_os = "watchos", test))]
    pub fn cached(path: std::path::PathBuf) -> Self {
        let mut stream = Self::new(None);
        stream.cached_path = Some(path);
        stream
    }

    #[cfg(any(target_os = "watchos", test))]
    pub fn failed(&self) -> bool {
        self.inner.0.lock().unwrap_or_else(|e| e.into_inner()).receipt == Receipt::Failed
    }

    fn change(&self, change: impl FnOnce(&mut Buffer)) {
        change(&mut self.inner.0.lock().unwrap_or_else(|e| e.into_inner()));
        self.inner.1.notify_all();
    }

    pub fn push(&self, chunk: &[u8]) {
        self.publish(chunk, 0);
    }

    fn publish(&self, chunk: &[u8], _written: u64) {
        self.change(|b| {
            if b.receipt == Receipt::Receiving {
                #[cfg(any(target_os = "watchos", test))]
                if b.file.is_some() && b.data.is_empty() && _written == b.file_bytes + chunk.len() as u64 {
                    b.file_bytes = _written;
                    return;
                }
                Arc::get_mut(&mut b.data).expect("receiving bytes are private").extend_from_slice(chunk);
            }
        });
    }

    /// The producer reached a successful EOF (not a read error or a cancelled
    /// request). Known byte lengths must agree before analysis may use the data.
    pub fn finish(&self) {
        self.change(|b| {
            if b.receipt == Receipt::Receiving {
                let len = b.received();
                b.receipt = if len > 0 && b.total.is_none_or(|n| n == len) { Receipt::Complete } else { Receipt::Failed };
                b.total.get_or_insert(len);
            }
        });
    }

    /// Wake playback readers, but never publish a partial file for analysis.
    pub fn fail(&self) {
        self.change(|b| {
            if b.receipt == Receipt::Receiving {
                b.receipt = Receipt::Failed;
            }
        });
    }

    pub fn cancel(&self) {
        self.change(|b| {
            b.cancelled = true;
            if b.receipt == Receipt::Receiving {
                b.receipt = Receipt::Failed;
            }
        });
    }

    /// Does not wait for data. Switching songs after EOF doesn't revoke a
    /// complete file; the analysis job has its own cancellation token.
    pub(crate) fn complete_bytes(&self) -> Option<Arc<Vec<u8>>> {
        let b = self.inner.0.lock().unwrap_or_else(|e| e.into_inner());
        (b.receipt == Receipt::Complete && b.file_bytes == 0).then(|| Arc::clone(&b.data))
    }
    pub fn cancelled(&self) -> bool {
        self.inner.0.lock().unwrap_or_else(|e| e.into_inner()).cancelled
    }

    pub fn is_complete(&self) -> bool {
        self.cached_path.is_some() || self.inner.0.lock().unwrap_or_else(|e| e.into_inner()).receipt == Receipt::Complete
    }

    #[cfg(any(target_os = "watchos", test))]
    pub(crate) fn watch(total: Option<u64>, seconds: f64, file: Option<std::fs::File>) -> Self {
        let mut stream = Self::new(total);
        stream.start_bytes = Self::start_bytes(total, seconds);
        if let Some(file) = file {
            stream.change(|b| {
                b.data = Arc::default();
                b.file = Some(Arc::new(file));
            });
        }
        stream
    }

    #[cfg(any(target_os = "watchos", test))]
    pub(crate) fn cache_chunk(&self, chunk: &[u8], sink: Option<&mut crate::audio_cache::StreamSink>) {
        let written = sink.map_or(0, |s| { s.write(chunk); s.written() });
        self.publish(chunk, written);
    }

    /// Target about three seconds of encoded audio, with conservative bounds
    /// for missing or incorrect length metadata. The time budget still applies.
    #[cfg(any(target_os = "watchos", test))]
    pub(crate) fn start_bytes(total: Option<u64>, seconds: f64) -> usize {
        let estimated = if seconds.is_finite() && seconds >= 1.0 {
            (total.unwrap_or(0) as f64 * 3.0 / seconds).ceil() as u64
        } else { 0 };
        estimated.clamp(96 * 1024, 1536 * 1024).min(total.unwrap_or(u64::MAX)) as usize
    }

    #[cfg(target_os = "watchos")]
    fn has_prefix(&self) -> bool {
        self.inner.0.lock().unwrap_or_else(|e| e.into_inner()).received() >= self.start_bytes as u64
    }

    /// Let the first cellular burst arrive before starting the decoder.
    /// Only the audio worker waits. EOF, errors and track changes wake it.
    #[cfg(any(target_os = "watchos", test))]
    fn prebuffer(&self, budget: Duration) {
        if self.cached_path.is_some() { return; }
        let (lock, arrived) = &*self.inner;
        let buffer = lock.lock().unwrap_or_else(|e| e.into_inner());
        let target = self.start_bytes;
        let _result = arrived.wait_timeout_while(buffer, budget, |b| {
            b.receipt == Receipt::Receiving && b.received() < target as u64
        });
    }

    fn reader(&self) -> Reader {
        Reader { stream: self.clone(), at: 0 }
    }

    fn total(&self) -> Option<u64> {
        self.inner.0.lock().unwrap_or_else(|e| e.into_inner()).total
    }
}

struct Reader {
    stream: Stream,
    at: u64,
}

/// Maximum time a playback reader waits with zero incoming bytes before
/// declaring a network stall so decoders and track-end logic can never hang.
const STREAM_STALL_TIMEOUT: Duration = Duration::from_secs(25);

impl Read for Reader {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        if into.is_empty() { return Ok(0); }
        let (lock, arrived) = &*self.stream.inner;
        let mut buffer = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut changed = Instant::now();
        let mut last_have = buffer.received();
        loop {
            if buffer.cancelled {
                return Ok(0);
            }
            let have = buffer.received();
            #[cfg(any(target_os = "watchos", test))]
            if self.at < buffer.file_bytes && let Some(file) = buffer.file.clone() {
                let available = (buffer.file_bytes - self.at).min(into.len() as u64) as usize;
                drop(buffer); // File reads must never hold up the download or cancellation.
                #[cfg(unix)]
                let n = std::os::unix::fs::FileExt::read_at(&*file, &mut into[..available], self.at)?;
                #[cfg(windows)]
                let n = std::os::windows::fs::FileExt::seek_read(&*file, &mut into[..available], self.at)?;
                if n == 0 { return Err(std::io::ErrorKind::UnexpectedEof.into()); }
                self.at += n as u64;
                return Ok(n);
            }
            if self.at < have {
                let from = (self.at - buffer.file_bytes) as usize;
                let n = into.len().min(buffer.data.len() - from);
                into[..n].copy_from_slice(&buffer.data[from..from + n]);
                self.at += n as u64;
                return Ok(n);
            }
            match buffer.receipt {
                Receipt::Complete => return Ok(0),
                Receipt::Failed => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                Receipt::Receiving => {
                    if have != last_have {
                        last_have = have;
                        changed = Instant::now();
                    } else if changed.elapsed() >= STREAM_STALL_TIMEOUT {
                        return Err(std::io::ErrorKind::TimedOut.into());
                    }
                }
            }
            #[cfg(any(target_os = "watchos", test))]
            let _waiting = crate::watch_health::HEALTH.waiting();
            let wait = STREAM_STALL_TIMEOUT.saturating_sub(changed.elapsed());
            buffer = arrived.wait_timeout(buffer, wait).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let (lock, arrived) = &*self.stream.inner;
        let mut buffer = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut last_len = buffer.received();
        let mut changed = Instant::now();
        let end = loop {
            if buffer.cancelled { return Err(std::io::ErrorKind::Interrupted.into()); }
            if let Some(total) = buffer.total {
                break total;
            }
            if buffer.receipt != Receipt::Receiving {
                break buffer.received();
            }
            if !matches!(to, SeekFrom::End(_)) {
                break 0;
            }
            if last_len != buffer.received() {
                last_len = buffer.received();
                changed = Instant::now();
            } else if changed.elapsed() >= STREAM_STALL_TIMEOUT {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            #[cfg(any(target_os = "watchos", test))]
            let _waiting = crate::watch_health::HEALTH.waiting();
            let wait = STREAM_STALL_TIMEOUT.saturating_sub(changed.elapsed());
            buffer = arrived.wait_timeout(buffer, wait).unwrap_or_else(|e| e.into_inner()).0;
        };
        self.at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
            SeekFrom::End(by) => end.checked_add_signed(by),
        }.ok_or(std::io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

impl MediaSource for Reader {
    fn is_seekable(&self) -> bool {
        true
    }

    /// The length, which symphonia's MP4 reader needs: without it, it
    /// never finds the end of an AAC song.
    fn byte_len(&self) -> Option<u64> {
        self.stream.total()
    }
}

/// Open the same track/codec, with the same gapless options, for playback
/// and for a separate strict full-file pass. Opening this does not meter PCM.
struct TrackDecoder {
    format: Box<dyn FormatReader>,
    codec: Box<dyn Codec>,
    track: u32,
    params: CodecParameters,
}

impl TrackDecoder {
    fn open(source: Box<dyn MediaSource>, verify: bool) -> Result<Self, String> {
        let probed = symphonia::default::get_probe()
            .format(
                &Hint::new(),
                MediaSourceStream::new(source, Default::default()),
                &FormatOptions { enable_gapless: true, ..Default::default() },
                &MetadataOptions::default(),
            )
            .map_err(|e| e.to_string())?;
        let format = probed.format;
        let track = format.tracks().iter()
            .find(|track| track.codec_params.codec != symphonia::core::codecs::CODEC_TYPE_NULL)
            .ok_or("没有音轨")?;
        let (track, params) = (track.id, track.codec_params.clone());
        let codec = symphonia::default::get_codecs().make(&params, &DecoderOptions { verify }).map_err(|e| e.to_string())?;
        Ok(Self { format, codec, track, params })
    }
}

/// A song's samples as symphonia decodes them, for the output. A packet
/// that does not decode is skipped; past a few in a row the song ends.
struct Decoded {
    input: TrackDecoder,
    channels: u16,
    rate: u32,
    total: Option<Duration>,
    samples: SampleBuffer<f32>,
    at: usize,
    /// Samples to drop after a seek, to land where it was asked.
    skip: usize,
    /// The low-pass filter of the low end, as it was after the last sample.
    low: f32,
    /// What follows the beat, while something listens for it.
    beats: Option<Beats>,
}

impl Decoded {
    fn open(stream: &Stream) -> Result<Self, String> {
        let source: Box<dyn MediaSource> = match &stream.cached_path {
            Some(path) => Box::new(std::fs::File::open(path).map_err(|e| e.to_string())?),
            None => Box::new(stream.reader()),
        };
        let input = TrackDecoder::open(source, false)?;
        let rate = input.params.sample_rate.unwrap_or(44_100);
        let total = input.params.n_frames.map(|frames| Duration::from_secs_f64(frames as f64 / f64::from(rate)));
        let channels = input.params.channels.map_or(2, |channels| channels.count() as u16);
        let mut decoded = Self {
            input,
            channels,
            rate,
            total,
            samples: SampleBuffer::new(0, SignalSpec::new_with_layout(rate, Layout::Stereo)),
            at: 0,
            skip: 0,
            low: 0.0,
            beats: None,
        };
        // The first packet tells the real layout, which a stream may not
        // have said in its header.
        decoded.refill();
        Ok(decoded)
    }

    /// The next packet of the track decoded; false at the end.
    /// The loudness of the samples just decoded, and of their low end.
    fn meter(&mut self) {
        let channels = self.channels.max(1) as usize;
        let frames = self.samples.len() / channels;
        if frames == 0 {
            return;
        }
        let alpha = 1.0 - (-2.0 * std::f32::consts::PI * 150.0 / self.rate.max(1) as f32).exp();
        if !FOLLOW_BEAT.load(Ordering::Relaxed) {
            self.beats = None;
        } else if self.beats.is_none() {
            self.beats = Some(Beats::new(self.rate, BEAT_LEAD));
        }
        let (mut all, mut low) = (0.0f32, 0.0f32);
        for frame in self.samples.samples().chunks_exact(channels) {
            let mono = frame.iter().sum::<f32>() / channels as f32;
            self.low += alpha * (mono - self.low);
            all += mono * mono;
            low += self.low * self.low;
            if let Some(beat) = self.beats.as_mut().and_then(|beats| beats.hear(mono)) {
                BEAT_STRENGTH.store(beat.strength.to_bits(), Ordering::Relaxed);
                BEAT_BPM.store(beat.bpm.to_bits(), Ordering::Relaxed);
                BEATS.fetch_add(1, Ordering::Relaxed);
            }
        }
        LEVEL.store((all / frames as f32).sqrt().to_bits(), Ordering::Relaxed);
        BASS.store((low / frames as f32).sqrt().to_bits(), Ordering::Relaxed);
    }

    fn refill(&mut self) -> bool {
        let mut failures = 0;
        loop {
            let packet = match self.input.format.next_packet() {
                Ok(packet) => packet,
                Err(_) => return false,
            };
            if packet.track_id() != self.input.track {
                continue;
            }
            // A RIFF data chunk may advertise bytes past physical EOF. In
            // Symphonia 0.5 this can yield the same empty packet indefinitely.
            if packet.buf().is_empty() { return false; }
            match self.input.codec.decode(&packet) {
                Ok(audio) => {
                    let spec = *audio.spec();
                    // Decode straight into a reusable interleaved packet.
                    let channels = spec.channels.count();
                    if channels == 0 || spec.rate == 0 { return false; }
                    if audio.frames() == 0 { continue; }
                    if audio.frames() * channels > self.samples.capacity() {
                        self.samples = SampleBuffer::new(audio.capacity() as u64, spec);
                    }
                    self.samples.copy_interleaved_ref(audio);
                    self.channels = channels as u16;
                    self.rate = spec.rate;
                    #[cfg(not(target_os = "watchos"))]
                    self.meter();
                    self.at = self.skip.min(self.samples.len());
                    self.skip -= self.at;
                    if self.at < self.samples.len() {
                        return true;
                    }
                }
                Err(symphonia::core::errors::Error::DecodeError(_)) if failures < 8 => failures += 1,
                Err(symphonia::core::errors::Error::ResetRequired) => self.input.codec.reset(),
                Err(_) => return false,
            }
        }
    }
}

impl Iterator for Decoded {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.at >= self.samples.len() && !self.refill() {
            return None;
        }
        let sample = self.samples.samples()[self.at];
        self.at += 1;
        Some(sample)
    }
}

impl Source for Decoded {
    /// One span to the end: a song keeps its rate and channels. rodio
    /// starts its resampler afresh at each span, so a span per packet put a
    /// click at every packet, tens a second, heard as a low buzz, and after
    /// the one-sample span between packets swapped left and right.
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        self.total
    }
    fn try_seek(&mut self, at: Duration) -> Result<(), rodio::source::SeekError> {
        let time = Time::new(at.as_secs(), f64::from(at.subsec_nanos()) / 1e9);
        let seeked = self.input.format
            .seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(self.input.track) })
            .map_err(|e| rodio::source::SeekError::Other(Box::new(e)))?;
        self.input.codec.reset();
        self.samples.clear();
        // The beat is found again from where it lands.
        self.beats = None;
        self.at = 0;
        self.skip = seeked.required_ts.saturating_sub(seeked.actual_ts) as usize * usize::from(self.channels);
        Ok(())
    }
}

enum Command {
    Play(u64, Stream, f32, f64),
    Pause,
    Resume,
    Seek(f64),
    Volume(f32),
    Exclusive(bool),
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    RouteChanged,
    #[cfg(target_os = "watchos")]
    WatchAudioEvent,
    #[cfg(target_os = "watchos")]
    WatchHold,
    #[cfg(target_os = "watchos")]
    WatchResume(u64),
    Stop,
}

#[derive(Debug, Clone, Default)]
pub struct Status {
    /// Token of the track that `position` / `playing` / `active` belong to.
    pub token: Option<u64>,
    /// Seconds into the song.
    pub position: f64,
    pub playing: bool,
    /// True when the audio thread currently holds an active sink or suspended track.
    pub active: bool,
    /// The song of this token has played to its end.
    pub ended: Option<u64>,
    /// The song of this token was paused externally (e.g. AirPods pulled by iPhone).
    pub external_pause: Option<u64>,
    // A detach can also occur between songs while waiting for the next URL.
    #[cfg(any(target_os = "watchos", test))]
    pub route_lost_while_loading: bool,
    #[cfg(any(target_os = "watchos", test))]
    pub session_events: Vec<crate::watch_session::Event>,
    #[cfg(target_os = "watchos")]
    pub same_headphones: bool,
    pub error: Option<String>,
    /// Token associated with `error` when tied to a specific track.
    pub error_token: Option<u64>,
    /// The track whose sink actually opened (including while paused).
    pub gain_token: Option<u64>,
    /// Track gain applied in the signal path, before the user's independent volume.
    pub effective_gain_db: f32,
    /// The active USB route negotiated bit-perfect mixing, not merely a requested DAC.
    pub bit_perfect_bypass: bool,
    /// A USB output is plugged in, as far as anything wanted one.
    pub usb_plugged: bool,
    /// It is plugged in, and the song plays without it.
    pub usb_refused: bool,
    /// How the USB DAC plays now that the song has it alone; empty otherwise.
    pub usb_format: String,
}

pub struct Audio {
    commands: mpsc::Sender<Command>,
    status: Arc<Mutex<Status>>,
}

impl Audio {
    pub fn start(
        volume: f32,
        exclusive: bool,
        #[cfg(target_os = "watchos")] notify: impl Fn() + Send + 'static,
    ) -> Self {
        let (commands, receive) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = status.clone();
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", target_os = "watchos"))]
        let wake = commands.clone();
        let _ = std::thread::Builder::new()
            .name("enji-audio".into())
            .spawn(move || {
                run(
                    receive,
                    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", target_os = "watchos"))]
                    wake,
                    shared,
                    volume,
                    exclusive,
                    #[cfg(target_os = "watchos")]
                    notify,
                )
            });
        Self { commands, status }
    }

    /// Make one normalization decision for this play. Seeks and route changes
    /// keep it; a bit-perfect route bypasses it only while that route is used.
    pub fn play(&self, token: u64, stream: Stream, gain_db: f32, from: f64) {
        let _ = self.commands.send(Command::Play(token, stream, gain_db, from));
    }
    pub fn pause(&self) {
        let _ = self.commands.send(Command::Pause);
    }
    pub fn resume(&self) {
        let _ = self.commands.send(Command::Resume);
    }
    #[cfg(target_os = "watchos")]
    pub fn hold(&self) {
        let _ = self.commands.send(Command::WatchHold);
    }
    #[cfg(target_os = "watchos")]
    pub fn resume_headphones(&self, token: u64) {
        let _ = self.commands.send(Command::WatchResume(token));
    }
    pub fn seek(&self, seconds: f64) {
        let _ = self.commands.send(Command::Seek(seconds));
    }
    pub fn volume(&self, volume: f32) {
        let _ = self.commands.send(Command::Volume(volume));
    }
    pub fn stop(&self) {
        let _ = self.commands.send(Command::Stop);
    }
    /// Whether a USB DAC is to be used alone, the song playing moving at once.
    pub fn exclusive(&self, on: bool) {
        let _ = self.commands.send(Command::Exclusive(on));
    }

    /// Seconds into the song, as often as words change.
    pub fn position(&self) -> f64 {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).position
    }

    /// A song plays now.
    pub fn playing(&self) -> bool {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).playing
    }

    /// What the thread last reported; one-shot events are consumed once.
    pub fn status(&self) -> Status {
        let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
        let now = status.clone();
        status.ended = None;
        status.external_pause = None;
        #[cfg(any(target_os = "watchos", test))]
        {
            status.route_lost_while_loading = false;
            status.session_events.clear();
        }
        status.error = None;
        status.error_token = None;
        now
    }
}

fn routed_gain(requested: f32, bit_perfect: bool) -> f32 {
    if bit_perfect || !requested.is_finite() { 0.0 } else { requested.clamp(-120.0, 60.0) }
}

enum StartError {
    Decode(String),
    Output(String),
}

impl StartError {
    fn into_message(self) -> String {
        match self {
            Self::Decode(message) | Self::Output(message) => message,
        }
    }
}

/// Playback position and pause state preserved while all audio outputs are
/// temporarily disconnected on desktop, so playback resumes cleanly once a
/// device returns.
#[derive(Clone, Copy, Debug)]
struct Suspended {
    at: Duration,
    paused: bool,
}

fn seek_sink(output: &Output, sink: &Sink, at: Duration) -> bool {
    struct SeekingGuard<'a>(&'a Output);
    impl Drop for SeekingGuard<'_> {
        fn drop(&mut self) {
            self.0.set_seeking(false);
        }
    }
    output.set_seeking(true);
    let _guard = SeekingGuard(output);
    sink.try_seek(at).is_ok()
}

/// `stream` playing on `output` from its start. Choose the gain only after
/// the sink opens: a requested USB route may really have fallen back.
fn start_with_pause(
    output: &mut Output,
    stream: &Stream,
    volume: f32,
    gain_db: f32,
    start_paused: bool,
) -> Result<Sink, StartError> {
    let source = Decoded::open(stream)
        .map_err(|e| StartError::Decode(format!("无法解码这首歌：{e}")))?;
    let sink = output.sink(source.rate).map_err(StartError::Output)?;
    #[cfg(target_os = "watchos")]
    let source = crate::watch_pcm::stereo(source);
    let gain_db = routed_gain(gain_db, output.bit_perfect());
    sink.set_volume(volume);
    if start_paused {
        sink.pause();
    }
    if gain_db == 0.0 {
        sink.append(source);
    } else {
        sink.append(source.amplify(10.0f32.powf(gain_db / 20.0)));
    }
    Ok(sink)
}

/// Starts `stream` at `at` on what `output` gives now, preserving `paused`.
fn restore_on(
    output: &mut Output,
    stream: &Stream,
    volume: f32,
    gain_db: f32,
    at: Duration,
    paused: bool,
) -> Result<Sink, StartError> {
    let sink = start_with_pause(output, stream, volume, gain_db, true)?;
    let need_seek = !at.is_zero();
    let mute_during_seek = paused || need_seek;
    if mute_during_seek {
        output.mute(true);
    }
    let woke = output.wake();
    if woke {
        if need_seek && !output.is_broken() {
            let _ = seek_sink(output, &sink, at);
        }
        if paused {
            output.rest();
        } else {
            sink.play();
        }
    }
    if mute_during_seek {
        output.mute(false);
    }
    if cfg!(target_os = "watchos") && !woke {
        return Err(StartError::Output("无法恢复音频输出".into()));
    }
    Ok(sink)
}

/// Coalesce queued track switches so rapid Next/Previous taps skip superseded
/// `Play`/`Stop` commands instead of blocking on stale decoders.
fn coalesce_command(first: Command, commands: &mpsc::Receiver<Command>) -> Command {
    let mut current = first;
    if !matches!(current, Command::Play(..) | Command::Stop) {
        return current;
    }
    while let Ok(next) = commands.try_recv() {
        match next {
            Command::Play(..) | Command::Stop => {
                if let Command::Play(_, old_stream, ..) = current {
                    old_stream.cancel();
                }
                current = next;
            }
            // Drop stale pause/resume/seek that targeted the superseded track.
            Command::Pause | Command::Resume | Command::Seek(_) => {}
            other => {
                // Keep non-track commands (volume/exclusive/route) only if we didn't overwrite Play.
                if matches!(current, Command::Stop) {
                    current = other;
                }
            }
        }
    }
    current
}

fn run(
    commands: mpsc::Receiver<Command>,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", target_os = "watchos"))]
    wake: mpsc::Sender<Command>,
    status: Arc<Mutex<Status>>,
    mut volume: f32,
    exclusive: bool,
    #[cfg(target_os = "watchos")] notify: impl Fn(),
) {
    let report = |f: &dyn Fn(&mut Status)| f(&mut status.lock().unwrap_or_else(|e| e.into_inner()));
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    let mut output = Output::open_desktop(wake);
    #[cfg(target_os = "watchos")]
    let mut output = {
        let wake_watch = wake.clone();
        match Output::open_watch(move || {
            let _ = wake_watch.send(Command::WatchAudioEvent);
        }) {
            Ok(found) => found,
            Err(e) => {
                let message = format!("没有可用的音频输出：{e}");
                report(&|s| s.error = Some(message.clone()));
                return;
            }
        }
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux", target_os = "watchos")))]
    let mut output = match Output::open() {
        Ok(found) => found,
        Err(e) => {
            let message = format!("没有可用的音频输出：{e}");
            report(&|s| s.error = Some(message.clone()));
            return;
        }
    };
    let _ = output.set_exclusive(exclusive);
    let mut sink: Option<Sink> = None;
    let mut current: Option<u64> = None;
    // What plays, to start it again on another output.
    let mut song: Option<Stream> = None;
    let mut suspended: Option<Suspended> = None;
    let mut missing_since: Option<Instant> = None;
    let mut no_output_reported = false;
    let mut gain_db = 0.0;
    let mut looked = Instant::now();
    #[cfg(target_os = "watchos")]
    let mut route_check = crate::watch_session::RouteCheck::default();
    loop {
        let mut moving = false;
        #[cfg(target_os = "watchos")]
        let received = {
            // Commands and audio route notifications wake this wait immediately.
            output.expire_park();
            if let Some(active) = sink.as_ref().filter(|s| !s.is_paused()) {
                // Decode runs ahead. Sleep longer mid-song, then wait just for
                // the audible tail before announcing EOF.
                let wait = if active.empty() {
                    output.buffered(true).clamp(Duration::from_millis(20), Duration::from_millis(360))
                } else {
                    Duration::from_millis(360)
                };
                commands.recv_timeout(wait)
            } else if output.is_parked() {
                commands.recv_timeout(Duration::from_millis(920))
            } else if let Some(wait) = route_check.wait() {
                commands.recv_timeout(wait)
            } else {
                // An idle watch needs no polling. Commands and route events wake recv().
                commands.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
            }
        };
        #[cfg(not(target_os = "watchos"))]
        let received = commands
            .recv_timeout(Duration::from_millis(30))
            .map(|cmd| coalesce_command(cmd, &commands));
        #[cfg(target_os = "watchos")]
        let mut watch_changed = matches!(&received, Ok(Command::Play(..) | Command::Resume | Command::WatchResume(_)));
        match received {
            Ok(Command::Play(token, stream, requested, from)) => {
                #[cfg(target_os = "watchos")]
                if current.is_some() || !stream.is_complete() && !stream.has_prefix() {
                    output.rest();
                }
                sink = None;
                current = None;
                song = None;
                suspended = None;
                gain_db = requested;
                #[cfg(target_os = "watchos")]
                stream.prebuffer(Duration::from_millis(1100));
                if stream.cancelled() {
                    output.rest();
                    continue;
                }
                output.refresh_before_play();
                let seek_first = cfg!(target_os = "watchos") && from > 0.0;
                match start_with_pause(&mut output, &stream, volume, gain_db, seek_first) {
                    Ok(next) => {
                        // The watch's PCM worker can seek while hardware is off.
                        // Never play the intro when resuming or changing quality.
                        if seek_first {
                            if !seek_sink(&output, &next, Duration::from_secs_f64(from)) {
                                if !stream.cancelled() {
                                    report(&|s| {
                                        s.error = Some("暂时无法恢复播放进度，请重试".into());
                                        s.error_token = Some(token);
                                    });
                                }
                                continue;
                            }
                            next.play();
                        }
                        if stream.cancelled() { continue; }
                        let woke = output.wake();
                        sink = Some(next);
                        current = Some(token);
                        song = Some(stream);
                        output.mark_missing(false);
                        missing_since = None;
                        no_output_reported = false;
                        #[cfg(target_os = "watchos")]
                        if !woke {
                            if let Some(active) = &sink {
                                active.pause();
                            }
                            report(&|s| {
                                s.external_pause = Some(token);
                                s.error = Some("音频输出未就绪，请连接耳机后点击播放".to_string());
                                s.error_token = Some(token);
                            });
                        }
                        #[cfg(not(target_os = "watchos"))]
                        if !woke || output.is_broken() {
                            moving = output.moved();
                        }
                    }
                    Err(StartError::Output(message)) if output.can_suspend_on_output_error() => {
                        output.release();
                        output.mark_missing(true);
                        current = Some(token);
                        song = Some(stream);
                        suspended = Some(Suspended {
                            at: Duration::ZERO,
                            paused: false,
                        });
                        missing_since.get_or_insert_with(Instant::now);
                        if !no_output_reported {
                            no_output_reported = true;
                            report(&|s| {
                                s.error = Some(format!(
                                    "没有可用的音频输出，接入设备后将自动恢复：{message}"
                                ));
                                s.error_token = Some(token);
                            });
                        }
                    }
                    Err(err) => {
                        output.rest();
                        if !stream.cancelled() {
                            let message = err.into_message();
                            report(&|s| {
                                s.error = Some(message.clone());
                                s.error_token = Some(token);
                            });
                        }
                    }
                }
            }
            #[cfg(target_os = "watchos")]
            Ok(Command::WatchHold) => {
                output.hold();
                if let Some(active) = &sink { active.pause(); }
                if let Some(saved) = &mut suspended { saved.paused = true; }
            }
            #[cfg(target_os = "watchos")]
            Ok(Command::WatchResume(token)) => {
                if current == Some(token) && let Some(active) = sink.as_ref().filter(|s| s.is_paused()) {
                    active.play();
                    if !output.resume_headphones() {
                        active.pause();
                        report(&|s| s.external_pause = current);
                    } else {
                        crate::watch_health::HEALTH.resumed();
                    }
                }
            }
            Ok(Command::Pause) => {
                #[cfg(target_os = "watchos")]
                output.suspend_session();
                if let Some(active) = &sink {
                    active.pause();
                    #[cfg(not(target_os = "watchos"))]
                    output.rest();
                } else if let Some(saved) = &mut suspended {
                    saved.paused = true;
                }
            }
            Ok(Command::Resume) => {
                if let Some(active) = &sink {
                    // Unpause before the producer wakes so it never queues paused silence.
                    #[cfg(target_os = "watchos")]
                    active.play();
                    let woke = output.wake();
                    #[cfg(target_os = "watchos")]
                    {
                        if !woke {
                            active.pause();
                            report(&|s| {
                                s.external_pause = current;
                                s.error = Some("音频输出未就绪，请重试播放".to_string());
                                s.error_token = current;
                            });
                        }
                    }
                    #[cfg(not(target_os = "watchos"))]
                    {
                        active.play();
                        if !woke || output.is_broken() {
                            moving = output.moved();
                        }
                    }
                } else if let Some(saved) = &mut suspended {
                    #[cfg(target_os = "watchos")]
                    {
                        if let Some(stream) = &song {
                            let at = saved.at;
                            if let Ok(next) = restore_on(&mut output, stream, volume, gain_db, at, false)
                            {
                                sink = Some(next);
                                suspended = None;
                            } else {
                                saved.paused = true;
                                report(&|s| {
                                    s.external_pause = current;
                                    s.error = Some("无法恢复音频输出，请检查蓝牙耳机连接".to_string());
                                    s.error_token = current;
                                });
                            }
                        }
                    }
                    #[cfg(not(target_os = "watchos"))]
                    {
                        saved.paused = false;
                        moving = output.moved();
                    }
                }
            }
            Ok(Command::Seek(seconds)) => {
                let target = Duration::from_secs_f64(seconds.max(0.0));
                #[cfg(target_os = "watchos")]
                if let Some(active) = sink.as_ref().filter(|s| s.is_paused()) {
                    // The PCM worker drives the seek without waking the speaker.
                    if !seek_sink(&output, active, target) {
                        report(&|s| s.error = Some("暂时无法跳转到该位置".into()));
                    }
                    report(&|s| s.position = active.get_pos().as_secs_f64());
                    continue;
                }
                if let Some(active) = sink.take() {
                    if output.is_broken() {
                        let paused = active.is_paused();
                        drop(active);
                        output.release();
                        #[cfg(target_os = "watchos")]
                        {
                            if let Some(stream) = &song
                                && let Ok(next) = restore_on(&mut output, stream, volume, gain_db, target, paused)
                            {
                                sink = Some(next);
                            } else {
                                suspended = Some(Suspended { at: target, paused });
                            }
                        }
                        #[cfg(not(target_os = "watchos"))]
                        {
                            suspended = Some(Suspended { at: target, paused });
                            moving = true;
                        }
                    } else {
                        // A seek waits for the output to read on.
                        let paused = active.is_paused();
                        if paused {
                            output.mute(true);
                        }
                        let woke = output.wake();
                        let mut seek_ok = false;
                        if woke {
                            seek_ok = seek_sink(&output, &active, target);
                            if paused {
                                output.rest();
                            }
                        }
                        if paused {
                            output.mute(false);
                        }
                        if !seek_ok
                            && let Some(stream) = &song
                        {
                            drop(active);
                            if let Ok(rebuilt) =
                                restore_on(&mut output, stream, volume, gain_db, target, paused)
                            {
                                sink = Some(rebuilt);
                            } else {
                                suspended = Some(Suspended { at: target, paused: true });
                            }
                        } else {
                            sink = Some(active);
                            #[cfg(not(target_os = "watchos"))]
                            if !woke || output.is_broken() {
                                moving = output.moved();
                            }
                        }
                    }
                } else if let Some(saved) = &mut suspended {
                    saved.at = target;
                }
            }
            Ok(Command::Volume(level)) => {
                volume = level;
                sink.iter().for_each(|sink| sink.set_volume(level));
            }
            Ok(Command::Exclusive(on)) => {
                moving = output.set_exclusive(on);
            }
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            Ok(Command::RouteChanged) => {
                moving = output.moved();
            }
            #[cfg(target_os = "watchos")]
            // Wakes recv_timeout. A single handler below also covers events
            // arriving during activation, seeks and other slow commands.
            Ok(Command::WatchAudioEvent) => {}
            Ok(Command::Stop) => {
                if sink.take().is_some() {
                    output.rest();
                }
                if output.is_broken() {
                    output.release();
                }
                output.mark_missing(false);
                current = None;
                song = None;
                suspended = None;
                missing_since = None;
                no_output_reported = false;
                report(&|s| {
                    s.token = None;
                    s.position = 0.0;
                    s.playing = false;
                    s.active = false;
                });
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        #[cfg(target_os = "watchos")]
        let (events, lost) = {
            let playing = sink.as_ref().is_some_and(|s| !s.is_paused());
            let mut events = output.session_events(playing);
            let pause = events.iter().any(crate::watch_session::Event::pauses);
            if route_check.update(Instant::now(), sink.is_some() && (!playing || pause), &events) {
                events.push(crate::watch_session::Event::RouteChanged);
            }
            let recover = !pause && playing && !output.is_engine_running();
            if recover { crate::watch_health::HEALTH.engine_stopped(); }
            let lost = pause || (recover && !output.wake());
            if lost {
                output.hold();
                if let Some(active) = &sink { active.pause(); }
                if let Some(saved) = &mut suspended { saved.paused = true; }
            }
            watch_changed |= lost || !events.is_empty();
            (events, lost)
        };
        if looked.elapsed() >= LOOK_AGAIN {
            looked = Instant::now();
            moving |= output.moved();
            if !moving
                && suspended.is_some()
                && !no_output_reported
                && missing_since.is_some_and(|since| since.elapsed() >= LOOK_AGAIN)
            {
                no_output_reported = true;
                report(&|s| {
                    s.error = Some("没有可用的音频输出，接入设备后将自动恢复".to_string());
                });
            }
        }
        if moving {
            if current.is_some()
                && let Some(stream) = &song
            {
                let target = if let Some(old) = sink.take() {
                    let state = Suspended {
                        at: old.get_pos(),
                        paused: old.is_paused(),
                    };
                    drop(old);
                    Some(state)
                } else {
                    suspended
                };
                if let Some(target) = target {
                    output.release();
                    match restore_on(&mut output, stream, volume, gain_db, target.at, target.paused) {
                        Ok(next) => {
                            sink = Some(next);
                            suspended = None;
                            output.mark_missing(false);
                            missing_since = None;
                            no_output_reported = false;
                        }
                        Err(StartError::Output(message)) if output.can_suspend_on_output_error() => {
                            output.release();
                            output.mark_missing(true);
                            suspended = Some(target);
                            let since = *missing_since.get_or_insert_with(Instant::now);
                            if !no_output_reported && since.elapsed() >= LOOK_AGAIN {
                                no_output_reported = true;
                                eprintln!(
                                    "enji-audio: output unavailable, waiting for device: {message}"
                                );
                                report(&|s| {
                                    s.error = Some(format!(
                                        "没有可用的音频输出，接入设备后将自动恢复：{message}"
                                    ));
                                });
                            }
                        }
                        Err(err) => {
                            let failed_token = current.take();
                            song = None;
                            suspended = None;
                            missing_since = None;
                            let message = err.into_message();
                            report(&|s| {
                                s.error = Some(message.clone());
                                s.error_token = failed_token;
                            });
                        }
                    }
                }
            } else {
                // No active song: release the stale output stream so the old
                // device is freed immediately and the next play opens the new
                // default output.
                output.release();
                output.mark_missing(false);
                missing_since = None;
                no_output_reported = false;
            }
        }
        let mut ended = false;
        #[cfg(target_os = "watchos")]
        let same_headphones = !events.is_empty() && output.same_headphones();
        {
            let mut now = status.lock().unwrap_or_else(|e| e.into_inner());
            // Publish the pause and audible position together before waking the worker.
            #[cfg(target_os = "watchos")]
            {
                if now.token != current { now.session_events.clear(); }
                if !events.is_empty() {
                    now.session_events.extend(events);
                    now.same_headphones = same_headphones;
                }
                if lost {
                    now.external_pause = current;
                    now.route_lost_while_loading = current.is_none();
                }
            }
            output.report(&mut now, current.is_some());
            now.token = current;
            now.active = sink.is_some() || suspended.is_some();
            match &sink {
                Some(sink) => {
                    #[cfg(not(target_os = "watchos"))]
                    { now.position = sink.get_pos().as_secs_f64(); }
                    #[cfg(target_os = "watchos")]
                    let (engine_ok, finished) = {
                        let running = output.is_engine_running();
                        let empty = sink.empty();
                        let queued = output.buffered(empty);
                        // The decoder runs ahead. Report the audible playhead, including
                        // when an interruption saves it for a subsequent resume.
                        now.position = sink.get_pos().saturating_sub(queued).as_secs_f64();
                        (running, empty && !sink.is_paused() && running && queued.is_zero())
                    };
                    #[cfg(not(target_os = "watchos"))]
                    let engine_ok = true;
                    #[cfg(not(target_os = "watchos"))]
                    let finished = sink.empty() && !output.is_broken();
                    #[cfg(target_os = "watchos")]
                    { now.playing = !sink.is_paused() && engine_ok && !finished; }
                    #[cfg(not(target_os = "watchos"))]
                    { now.playing = !sink.is_paused() && !sink.empty() && engine_ok; }
                    if finished
                        && let Some(token) = current.take()
                    {
                        now.ended = Some(token);
                        now.playing = false;
                        now.active = false;
                        song = None;
                        suspended = None;
                        ended = true;
                    }
                }
                None => {
                    now.position = suspended.map_or(0.0, |saved| saved.at.as_secs_f64());
                    now.playing = false;
                }
            }
            now.gain_token = current;
            now.bit_perfect_bypass = current.is_some() && output.bit_perfect();
            now.effective_gain_db = if current.is_some() { routed_gain(gain_db, now.bit_perfect_bypass) } else { 0.0 };
        }
        if ended {
            #[cfg(not(target_os = "watchos"))]
            output.rest();
            #[cfg(target_os = "watchos")]
            {
                sink = None;
                output.park();
            }
        }
        #[cfg(target_os = "watchos")]
        if ended || watch_changed { notify(); }
    }
}

#[cfg(test)]
mod tests {
    use super::{Decoded, Stream};
    use rodio::source::UniformSourceIterator;

    #[test]
    fn watch_prebuffer_wakes_for_data_eof_error_and_cancellation() {
        use std::{sync::mpsc, time::Duration};
        for action in [Stream::cancel, Stream::finish, Stream::fail, |s: &Stream| s.push(&[0; 3])] {
            let stream = Stream::new(Some(4));
            stream.push(&[1]);
            let worker = stream.clone();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                worker.prebuffer(Duration::from_secs(5));
                let _ = tx.send(());
            });
            assert!(rx.recv_timeout(Duration::from_millis(5)).is_err());
            action(&stream);
            rx.recv_timeout(Duration::from_secs(1)).unwrap();
        }
        Stream::new(None).prebuffer(Duration::ZERO);
    }

    /// Two seconds of a 440 Hz tone at 44.1 kHz as a WAV, the right channel
    /// half as loud as the left.
    fn tone() -> Vec<u8> {
        let frames = 88_200u32;
        let mut wav = Vec::new();
        let mut put = |bytes: &[u8]| wav.extend_from_slice(bytes);
        put(b"RIFF");
        put(&(36 + frames * 4).to_le_bytes());
        put(b"WAVEfmt ");
        put(&16u32.to_le_bytes());
        put(&1u16.to_le_bytes());
        put(&2u16.to_le_bytes());
        put(&44_100u32.to_le_bytes());
        put(&(44_100u32 * 4).to_le_bytes());
        put(&4u16.to_le_bytes());
        put(&16u16.to_le_bytes());
        put(b"data");
        put(&(frames * 4).to_le_bytes());
        for i in 0..frames {
            let left = (i as f32 / 44_100.0 * 440.0 * std::f32::consts::TAU).sin() * 16_000.0;
            put(&(left as i16).to_le_bytes());
            put(&((left / 2.0) as i16).to_le_bytes());
        }
        wav
    }

    #[test]
    fn only_a_successful_complete_receipt_survives_playback_cancellation() {
        use std::{io::Read, sync::Arc};
        let stream = Stream::new(None);
        assert_eq!(stream.reader().read(&mut []).unwrap(), 0);
        stream.push(b"abcd");
        assert!(stream.complete_bytes().is_none());
        stream.finish();
        let sealed = stream.complete_bytes().unwrap();
        assert_eq!(stream.total(), Some(4));
        stream.cancel();
        stream.fail();
        stream.push(b"late");
        assert_eq!(stream.reader().read(&mut [0; 1]).unwrap(), 0);
        assert_eq!(sealed.as_slice(), b"abcd");
        assert!(Arc::ptr_eq(&sealed, &stream.complete_bytes().unwrap()));

        for length in [Some(2), Some(6)] {
            let wrong = Stream::new(length);
            wrong.push(b"abcd");
            wrong.finish();
            assert!(wrong.complete_bytes().is_none());
            assert_eq!(wrong.reader().read_to_end(&mut Vec::new()).unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
        }
        for end in [Stream::fail, Stream::cancel] {
            let partial = Stream::new(None);
            partial.push(b"prefix");
            end(&partial);
            partial.finish();
            assert!(partial.complete_bytes().is_none());
        }
        let empty = Stream::new(None);
        empty.finish();
        assert!(empty.complete_bytes().is_none());
    }

    #[test]
    fn track_gain_is_bypassed_only_on_the_actual_bit_perfect_route() {
        let locked = -7.5;
        // Shared -> bit-perfect DAC -> ordinary USB mixer/shared fallback.
        assert_eq!([false, true, false].map(|route| super::routed_gain(locked, route)), [locked, 0.0, locked]);
        assert_eq!(super::routed_gain(f32::NAN, false), 0.0);
    }

    #[test]
    fn watch_partial_cache_rename_seek_and_disk_full_keep_bytes_in_order() {
        use std::io::{Read, Seek, SeekFrom};
        let part = std::env::temp_dir().join(format!("enji-{}.part", rand::random::<u64>()));
        let ready = part.with_extension("audio");
        std::fs::write(&part, b"abcdef").unwrap();
        let stream = Stream::watch(Some(10), 1.0, Some(std::fs::File::open(&part).unwrap()));
        stream.publish(b"abc", 3);
        let mut reader = stream.reader();
        let mut out = [0; 10];
        assert_eq!(reader.read(&mut out).unwrap(), 3);
        assert_eq!(&out[..3], b"abc");
        stream.publish(b"def", 6);
        assert_eq!(stream.inner.0.lock().unwrap().data.capacity(), 0);
        std::fs::rename(&part, &ready).unwrap();
        // A failed write leaves the confirmed count at six. Keep only the tail in RAM.
        stream.publish(b"ghij", 6);
        stream.finish();
        assert!(stream.is_complete());
        assert!(stream.complete_bytes().is_none());
        reader.seek(SeekFrom::Start(0)).unwrap();
        reader.read_exact(&mut out).unwrap();
        assert_eq!(&out, b"abcdefghij");
        reader.seek(SeekFrom::End(-5)).unwrap();
        reader.read_exact(&mut out[..5]).unwrap();
        assert_eq!(&out[..5], b"fghij");
        drop(reader);
        drop(stream);
        std::fs::remove_file(ready).unwrap();
    }

    #[test]
    fn watch_cancel_wakes_a_reader_waiting_for_missing_network_data() {
        use std::{io::Read, sync::mpsc, time::Duration};
        let input = Stream::watch(Some(128), 10.0, None);
        let mut reader = input.reader();
        let (done, result) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            done.send(reader.read(&mut [0u8; 12]).unwrap()).unwrap();
        });
        assert!(result.recv_timeout(Duration::from_millis(25)).is_err());
        input.cancel();
        assert_eq!(result.recv_timeout(Duration::from_secs(1)).unwrap(), 0);
        worker.join().unwrap();
    }

    #[test]
    fn watch_start_buffer_tracks_bitrate_and_bounds_bad_metadata() {
        assert_eq!(Stream::start_bytes(Some(8_000_000), 200.0), 120_000);
        assert_eq!(Stream::start_bytes(Some(72_000_000), 180.0), 1_200_000);
        assert_eq!(Stream::start_bytes(None, 0.0), 96 * 1024);
        assert_eq!(Stream::start_bytes(Some(777), 99.0), 777);
        assert_eq!(Stream::start_bytes(Some(u64::MAX), 1.0), 1536 * 1024);
    }

    #[test]
    fn watch_cached_file_decodes_and_seeks_without_a_second_buffer() {
        use rodio::Source;
        let path = std::env::temp_dir().join(format!("enji-{}.audio", rand::random::<u64>()));
        let wav = tone();
        std::fs::write(&path, &wav).unwrap();
        let disk = Stream::cached(path.clone());
        assert!(disk.is_complete());
        assert!(disk.complete_bytes().is_none());
        let memory = Stream::new(Some(wav.len() as u64));
        memory.push(&wav);
        memory.finish();
        let mut actual = Decoded::open(&disk).unwrap();
        let mut expected = Decoded::open(&memory).unwrap();
        for ms in [0, 1300, 270] {
            let at = std::time::Duration::from_millis(ms);
            actual.try_seek(at).unwrap();
            expected.try_seek(at).unwrap();
            let samples = actual.by_ref().take(1000).collect::<Vec<_>>();
            assert_eq!(samples.len(), 1000);
            assert!(samples.into_iter().eq(expected.by_ref().take(1000)));
        }
        drop(actual);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_seek_preserves_the_gain_on_the_actual_pcm_source() {
        use rodio::Source;
        use std::time::Duration;
        let wav = tone();
        let stream = Stream::new(Some(wav.len() as u64));
        stream.push(&wav);
        stream.finish();
        let mut original = Decoded::open(&stream).unwrap();
        let factor = 10.0f32.powf(-7.5 / 20.0);
        let mut scaled = Decoded::open(&stream).unwrap().amplify(factor);
        for millis in [270, 1_400, 420] {
            let at = Duration::from_millis(millis);
            original.try_seek(at).unwrap();
            scaled.try_seek(at).unwrap();
            let a: Vec<_> = original.by_ref().take(1000).collect();
            let b: Vec<_> = scaled.by_ref().take(1000).collect();
            assert_eq!((a.len(), b.len()), (1000, 1000));
            assert!(a.iter().zip(b).all(|(x, y)| (x * factor - y).abs() < 1e-6));
        }
    }

    #[test]
    fn a_resampled_song_keeps_its_channels_and_has_no_clicks() {
        let wav = tone();
        let stream = Stream::new(Some(wav.len() as u64));
        stream.push(&wav);
        stream.finish();
        let decoded = Decoded::open(&stream).expect("a WAV decodes");
        let mut out = Vec::new();
        for sample in UniformSourceIterator::<_, f32>::new(decoded, 2, 48_000) {
            out.push(sample);
        }
        let left: Vec<f32> = out.chunks_exact(2).map(|frame| frame[0]).collect();
        let swapped = out.chunks_exact(2).filter(|frame| (frame[1] - frame[0] / 2.0).abs() > 0.01).count();
        let clicks = left.windows(3).filter(|w| (w[2] - 2.0 * w[1] + w[0]).abs() > 0.02).count();
        assert!(left.len() > 90_000, "{} frames", left.len());
        assert_eq!((swapped, clicks), (0, 0));
    }
}
