//! The audio output of an Apple Watch. watchOS ships `AVFAudio` rather than
//! `AudioToolbox`, so `AVAudioEngine` pulls samples through an
//! `AVAudioSourceNode` from one buffered `rodio` sink.
//!
//! Route-change & interruption resilience (e.g. AirPods pulled away by iPhone):
//! - Subscribes to `AVAudioSessionInterruptionNotification`,
//!   `AVAudioSessionRouteChangeNotification`,
//!   `AVAudioEngineConfigurationChangeNotification`, and
//!   `AVAudioSessionMediaServicesWereResetNotification`.
//! - When AirPods disconnect (`OldDeviceUnavailable`) or an interruption begins,
//!   flags an immediate pause request so the UI never pretends to play.
//! - Keeps queued PCM and the decoder when watchOS takes focus, so an
//!   authorized resume can continue at the audible position.

use crate::{watch_pcm::{Pcm, RATE}, watch_session::{Event, SessionEvents}};
use block2::RcBlock;
use objc2::{
    AnyThread,
    rc::Retained,
    runtime::{AnyObject, Bool, ProtocolObject},
};
use objc2_avf_audio::{
    AVAudioEngine, AVAudioEngineConfigurationChangeNotification, AVAudioFormat, AVAudioFrameCount,
    AVAudioSession, AVAudioSessionActivationOptions, AVAudioSessionCategoryOptions,
    AVAudioSessionCategoryPlayback, AVAudioSessionInterruptionNotification,
    AVAudioSessionInterruptionOptionKey, AVAudioSessionInterruptionOptions,
    AVAudioSessionInterruptionType, AVAudioSessionInterruptionTypeKey,
    AVAudioSessionPortBluetoothA2DP, AVAudioSessionPortBluetoothLE, AVAudioSessionPortHeadphones,
    AVAudioSessionMediaServicesWereResetNotification, AVAudioSessionModeDefault,
    AVAudioSessionRouteChangeNotification, AVAudioSessionRouteChangeReason,
    AVAudioSessionRouteChangeReasonKey, AVAudioSessionRouteSharingPolicy, AVAudioSourceNode,
};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList, AudioTimeStamp};
use objc2_foundation::{
    NSError, NSNotification, NSNotificationCenter, NSNotificationName, NSNumber, NSObjectProtocol,
    NSString,
};
use rodio::Sink;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::{self, NonNull},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const CHANNELS: u16 = 2;
const LONG_FORM_ACTIVATE_TIMEOUT: Duration = Duration::from_secs(6);

/// The running watchOS output. Lives on the `enji-audio` thread.
pub struct Output {
    parked: Option<Instant>,
    session_active: bool,
    headphones: Option<String>,
    mixer: Arc<Pcm>,
    muted: Arc<AtomicBool>,
    events: Arc<SessionEvents>,
    engine: Retained<AVAudioEngine>,
    _source: Retained<AVAudioSourceNode>,
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl Drop for Output {
    fn drop(&mut self) {
        self.mixer.close();
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
            let center = NSNotificationCenter::defaultCenter();
            for token in self.observers.drain(..) {
                let any_obj: &AnyObject = ProtocolObject::as_ref(&*token);
                center.removeObserver(any_obj);
            }
            self.engine.stop();
        }));
    }
}

fn notification_uint(note: &NSNotification, key: Option<&NSString>) -> Option<usize> {
    let key = key?;
    let info = note.userInfo()?;
    let key_any: &AnyObject = key;
    let raw = info.objectForKey(key_any)?;
    let num = raw.downcast::<NSNumber>().ok()?;
    Some(num.unsignedIntegerValue())
}

// Only keep an in-memory route identifier. Never follow an automatic resume
// to a speaker, the phone's call profile or a different Bluetooth device.
fn current_headphones() -> Option<String> {
    unsafe {
        let outputs = AVAudioSession::sharedInstance().currentRoute().outputs();
        if outputs.count() != 1 { return None; }
        let port = outputs.firstObject()?;
        let kind = port.portType();
        if ![AVAudioSessionPortBluetoothA2DP, AVAudioSessionPortBluetoothLE, AVAudioSessionPortHeadphones]
            .contains(&Some(&*kind)) { return None; }
        let uid = port.UID().to_string();
        (!uid.is_empty()).then_some(uid)
    }
}

fn activate_session() -> bool {
    let outcome = catch_unwind(AssertUnwindSafe(|| unsafe {
        let session = AVAudioSession::sharedInstance();
        let (Some(category), Some(mode)) =
            (AVAudioSessionCategoryPlayback, AVAudioSessionModeDefault) else { return false };
        if let Err(err) = session.setCategory_mode_routeSharingPolicy_options_error(
            category,
            mode,
            AVAudioSessionRouteSharingPolicy::LongFormAudio,
            AVAudioSessionCategoryOptions::empty(),
        ) {
            eprintln!("enji: watch playback category failed: {err}");
            return false;
        }
        // Long-form activation lets watchOS select a reachable output. Falling
        // back to setActive(true) here would discard the route-sharing policy.
        let (tx, rx) = mpsc::channel();
        let completion = RcBlock::new(move |active: Bool, _err: *mut NSError| {
            let _ = tx.send(active.as_bool());
        });
        session.activateWithOptions_completionHandler(
            AVAudioSessionActivationOptions::empty(),
            &completion,
        );
        rx.recv_timeout(LONG_FORM_ACTIVATE_TIMEOUT).unwrap_or(false)
    }));
    outcome.unwrap_or(false)
}

fn build_engine(
    mixer: Arc<Pcm>,
    muted: Arc<AtomicBool>,
) -> Result<(Retained<AVAudioEngine>, Retained<AVAudioSourceNode>), String> {
    let format = unsafe {
        AVAudioFormat::initStandardFormatWithSampleRate_channels(
            AVAudioFormat::alloc(),
            f64::from(RATE),
            u32::from(CHANNELS),
        )
    }
    .ok_or_else(|| String::from("没有可用的音频输出格式"))?;

    let render = RcBlock::new(
        move |is_silence: NonNull<Bool>,
              _timestamp: NonNull<AudioTimeStamp>,
              frame_count: AVAudioFrameCount,
              output_data: NonNull<AudioBufferList>|
              -> i32 {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let req_frames = frame_count as usize;
                let mut silent = true;
                let is_muted = muted.load(Ordering::Acquire);
                // SAFETY: `AVAudioSourceNode` passes a valid `AudioBufferList`
                // and `is_silence` pointer; we strictly clamp every slice to
                // `mDataByteSize` so route changes can never overrun a buffer.
                unsafe {
                    let list = output_data.as_ptr();
                    let count = (*list).mNumberBuffers as usize;
                    let buffers = std::slice::from_raw_parts_mut(
                        ptr::addr_of_mut!((*list).mBuffers).cast::<AudioBuffer>(),
                        count,
                    );
                    if count >= 2 && !buffers[0].mData.is_null() && !buffers[1].mData.is_null() {
                        let cap0 = buffers[0].mDataByteSize as usize / size_of::<f32>();
                        let cap1 = buffers[1].mDataByteSize as usize / size_of::<f32>();
                        let frames = req_frames.min(cap0).min(cap1);
                        let left =
                            std::slice::from_raw_parts_mut(buffers[0].mData.cast::<f32>(), frames);
                        let right =
                            std::slice::from_raw_parts_mut(buffers[1].mData.cast::<f32>(), frames);
                        silent = is_muted || !mixer.planar(left, right);
                        if silent {
                            left.fill(0.0);
                            right.fill(0.0);
                        }
                        for extra in &mut buffers[2..] {
                            if !extra.mData.is_null() {
                                let samples = extra.mDataByteSize as usize / size_of::<f32>();
                                std::slice::from_raw_parts_mut(extra.mData.cast::<f32>(), samples)
                                    .fill(0.0);
                            }
                        }
                    } else if count == 1 && !buffers[0].mData.is_null() {
                        let ch = buffers[0].mNumberChannels.max(1) as usize;
                        let max_samples = buffers[0].mDataByteSize as usize / size_of::<f32>();
                        let total_samples = (req_frames.saturating_mul(ch)).min(max_samples);
                        let usable = total_samples - (total_samples % ch);
                        let out = std::slice::from_raw_parts_mut(
                            buffers[0].mData.cast::<f32>(),
                            usable,
                        );
                        silent = is_muted || !mixer.interleaved(out, ch);
                        if silent { out.fill(0.0); }
                    }
                    *is_silence.as_ptr() = Bool::new(silent);
                }
            }));
            0
        },
    );

    let source_node = unsafe {
        AVAudioSourceNode::initWithFormat_renderBlock(
            AVAudioSourceNode::alloc(),
            &format,
            ptr::from_ref(&*render).cast_mut(),
        )
    };

    let engine = unsafe { AVAudioEngine::new() };
    unsafe {
        engine.attachNode(&source_node);
        let main_mixer = engine.mainMixerNode();
        engine.connect_to_format(&source_node, &main_mixer, Some(&format));
    }
    Ok((engine, source_node))
}

// WatchKit sends these for the entire application, including while the
// playlist or settings page is open. A transition is not an interruption.
#[link(name = "WatchKit", kind = "framework")]
unsafe extern "C" {
    static WKApplicationWillResignActiveNotification: &'static NSString;
    static WKApplicationDidEnterBackgroundNotification: &'static NSString;
    static WKApplicationDidBecomeActiveNotification: &'static NSString;
}

fn register_observers(
    mixer: &Arc<Pcm>,
    events: &Arc<SessionEvents>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>> {
    let mut tokens = Vec::new();
    let center = NSNotificationCenter::defaultCenter();

    // The app is transitioning. Top up the existing decoder without touching
    // the audio session, resetting buffers or starting another download.
    for name in unsafe { [
        WKApplicationWillResignActiveNotification,
        WKApplicationDidEnterBackgroundNotification,
        WKApplicationDidBecomeActiveNotification,
    ] } {
        let pcm = Arc::clone(mixer);
        let block = RcBlock::new(move |_note: NonNull<NSNotification>| pcm.scene_changed());
        let tok = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &*block)
        };
        tokens.push(tok);
    }

    // 1. AVAudioSessionInterruptionNotification (calls, Siri, iPhone taking over audio focus)
    if let Some(name) = unsafe { AVAudioSessionInterruptionNotification } {
        let ev = Arc::clone(events);
        let wake_cb = Arc::clone(&wake);
        let block = RcBlock::new(move |note: NonNull<NSNotification>| {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let note_ref = unsafe { note.as_ref() };
                let kind = notification_uint(note_ref, unsafe { AVAudioSessionInterruptionTypeKey });
                let event = match kind.map(AVAudioSessionInterruptionType) {
                    Some(AVAudioSessionInterruptionType::Began) => {
                        crate::watch_health::HEALTH.interrupted();
                        Event::Began
                    }
                    Some(AVAudioSessionInterruptionType::Ended) => {
                        let options = notification_uint(note_ref, unsafe { AVAudioSessionInterruptionOptionKey });
                        Event::Ended { should_resume: options.is_some_and(|bits|
                            AVAudioSessionInterruptionOptions(bits).contains(AVAudioSessionInterruptionOptions::ShouldResume)) }
                    }
                    _ => return,
                };
                ev.push(event);
                wake_cb();
            }));
        });
        let tok = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &*block)
        };
        tokens.push(tok);
    }

    // 2. AVAudioSessionRouteChangeNotification (AirPods hijacked by iPhone / disconnected / connected)
    if let Some(name) = unsafe { AVAudioSessionRouteChangeNotification } {
        let ev = Arc::clone(events);
        let wake_cb = Arc::clone(&wake);
        let block = RcBlock::new(move |note: NonNull<NSNotification>| {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let note_ref = unsafe { note.as_ref() };
                let reason =
                    notification_uint(note_ref, unsafe { AVAudioSessionRouteChangeReasonKey })
                        .map(AVAudioSessionRouteChangeReason);
                match reason {
                    Some(
                        AVAudioSessionRouteChangeReason::OldDeviceUnavailable
                        | AVAudioSessionRouteChangeReason::NoSuitableRouteForCategory,
                    ) => {
                        ev.push(Event::Detached);
                    }
                    Some(AVAudioSessionRouteChangeReason::NewDeviceAvailable
                        | AVAudioSessionRouteChangeReason::RouteConfigurationChange) => ev.push(Event::RouteChanged),
                    // The system can report our own category change or the
                    // arrival of a different device while the engine is fine.
                    // Hardware format changes have a dedicated notification.
                    _ => return,
                }
                wake_cb();
            }));
        });
        let tok = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &*block)
        };
        tokens.push(tok);
    }

    // 3. AVAudioEngineConfigurationChangeNotification (hardware sample rate / route teardown)
    // Per Apple docs, NEVER deallocate/rebuild the engine synchronously inside this callback;
    // only flag and wake our audio thread.
    {
        let name: &NSNotificationName = unsafe { AVAudioEngineConfigurationChangeNotification };
        let ev = Arc::clone(events);
        let wake_cb = Arc::clone(&wake);
        let block = RcBlock::new(move |_note: NonNull<NSNotification>| {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                ev.invalidate();
                wake_cb();
            }));
        });
        let tok = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &*block)
        };
        tokens.push(tok);
    }

    // 4. AVAudioSessionMediaServicesWereResetNotification
    if let Some(name) = unsafe { AVAudioSessionMediaServicesWereResetNotification } {
        let ev = Arc::clone(events);
        let wake_cb = Arc::clone(&wake);
        let block = RcBlock::new(move |_note: NonNull<NSNotification>| {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                ev.push(Event::Reset);
                wake_cb();
            }));
        });
        let tok = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &*block)
        };
        tokens.push(tok);
    }

    tokens
}

impl Output {
    pub fn open_watch(wake: impl Fn() + Send + Sync + 'static) -> Result<Output, String> {
        let mixer = Pcm::new(std::iter::empty())?;
        let muted = Arc::new(AtomicBool::new(false));
        let events = Arc::new(SessionEvents::default());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);

        // Browsing playlists must not seize the AirPods or run an idle engine.
        // The first Play activates the session and starts the decoder.
        let (engine, source_node) = build_engine(Arc::clone(&mixer), Arc::clone(&muted))
            .inspect_err(|_| mixer.close())?;

        let observers = register_observers(&mixer, &events, wake);

        Ok(Output {
            parked: None,
            session_active: false,
            headphones: None,
            mixer,
            muted,
            events,
            engine,
            _source: source_node,
            observers,
        })
    }

    /// A sink playing through this output.
    pub fn sink(&mut self, _rate: u32) -> Result<Sink, String> {
        Ok(self.mixer.sink())
    }

    /// Tear down the old `AVAudioEngine` and spin up a fresh one attached to the
    /// same PCM queue, preserving the playing song and its position.
    fn rebuild_engine(&mut self) -> Result<(), String> {
        self.mixer.run(false);
        unsafe {
            self.engine.stop();
        }
        let (new_engine, new_source) =
            build_engine(Arc::clone(&self.mixer), Arc::clone(&self.muted))?;
        self.engine = new_engine;
        self._source = new_source;
        unsafe {
            self.engine
                .startAndReturnError()
                .map_err(|err| format!("音频引擎重启失败（{err}）"))?;
        }
        Ok(())
    }

    /// Called for play/resume, or after a stopped engine requests recovery.
    pub fn wake(&mut self) -> bool {
        self.start_output(false)
    }

    pub fn resume_headphones(&mut self) -> bool {
        // Activation can select a different output. Keep queued PCM private
        // until the running engine is confirmed on the original route.
        self.mute(true);
        let ready = self.start_output(true) && self.same_headphones() && !self.events.pause_pending();
        if !ready { self.hold(); }
        self.mute(false);
        ready
    }

    pub fn same_headphones(&self) -> bool {
        self.headphones.is_some() && self.headphones == current_headphones()
    }

    fn start_output(&mut self, automatic: bool) -> bool {
        if self.events.pause_pending() {
            return false;
        }
        if automatic && !self.same_headphones() { return false; }
        self.parked = None;
        if !self.is_broken() {
            self.mixer.run(true);
            return true;
        }
        // A remote Pause from one AirPod stops the engine but normally
        // leaves the long-form session active. Avoid asking watchOS to
        // choose an output again in the background on this fast path.
        if self.session_active && !self.events.needs_rebuild() && self.same_headphones() {
            let started = unsafe { self.engine.startAndReturnError().is_ok() && self.engine.isRunning() };
            if started {
                if self.events.pause_pending() || !self.same_headphones() {
                    self.hold();
                    return false;
                }
                self.mixer.run(true);
                return true;
            }
        }
        if !self.events.activate(activate_session, || std::thread::sleep(Duration::from_millis(350))) {
            self.events.invalidate();
            return false;
        }
        self.session_active = true;
        let route = current_headphones();
        if automatic && (route.is_none() || self.headphones != route) {
            self.suspend_session();
            return false;
        }
        self.headphones = route;
        let rebuild = self.events.take_rebuild();
        let started = !rebuild && unsafe {
            self.engine.prepare();
            self.engine.startAndReturnError().is_ok() && self.engine.isRunning()
        };
        if !started && let Err(err) = self.rebuild_engine() {
            self.events.invalidate();
            eprintln!("enji: {err}");
            return false;
        }
        if self.events.pause_pending() || !self.is_engine_running() {
            self.hold();
            return false;
        }
        self.mixer.run(true);
        true
    }

    /// Allow seek acknowledgement even when the hardware is paused.
    pub fn set_seeking(&self, on: bool) {
        self.mixer.seek(on);
    }

    /// Keep a healthy output for the immediate transition only. There is no
    /// decoder spin or periodic silent track to keep the application alive.
    pub fn park(&mut self) {
        self.mixer.stop();
        self.parked = Some(Instant::now());
    }

    pub fn expire_park(&mut self) {
        if self.parked.is_some_and(|at| at.elapsed() >= Duration::from_millis(900)) {
            self.rest();
        }
    }

    pub fn is_parked(&self) -> bool {
        self.parked.is_some()
    }

    pub fn rest(&mut self) {
        self.mixer.stop();
        self.pause_engine();
    }

    /// A headset pause may be followed by a matching Play. Do not deactivate
    /// the session and lose the system controls, or discard the unplayed tail.
    pub fn hold(&mut self) {
        self.mixer.run(false);
        self.pause_engine();
    }

    pub fn suspend_session(&mut self) {
        self.hold();
        if !std::mem::take(&mut self.session_active) { return; }
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
            let _ = AVAudioSession::sharedInstance().setActive_error(false);
        }));
    }

    fn pause_engine(&mut self) {
        self.parked = None;
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
            if self.engine.isRunning() {
                self.engine.pause();
            }
        }));
    }

    /// Silence output samples during paused seeks.
    pub fn mute(&self, on: bool) {
        self.muted.store(on, Ordering::Release);
    }

    pub fn session_events(&mut self, playing: bool) -> Vec<Event> {
        let events = self.events.take();
        if events.iter().any(Event::pauses) {
            // watchOS already deactivated the session on interruption. Asking
            // to deactivate it again can forfeit the later resume notification.
            if events.iter().any(|e| matches!(e, Event::Began | Event::Reset)) {
                self.session_active = false;
            }
        } else if playing && events.contains(&Event::RouteChanged) {
            self.headphones = current_headphones();
        }
        events
    }

    pub fn buffered(&self, ended: bool) -> Duration {
        self.mixer.buffered(ended)
    }

    /// True if an OS route/config/interruption event requires restarting/rebuilding.
    pub fn is_broken(&self) -> bool {
        !self.is_engine_running() || self.events.needs_rebuild()
    }

    /// True when the audio hardware engine is actually pulling samples right now.
    pub fn is_engine_running(&self) -> bool {
        unsafe { self.engine.isRunning() }
    }
}
