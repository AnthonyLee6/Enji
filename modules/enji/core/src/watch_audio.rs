//! The audio output of an Apple Watch. watchOS ships `AVFAudio` rather than
//! `AudioToolbox`, so `AVAudioEngine` pulls samples through an
//! `AVAudioSourceNode` from the same `rodio` mixer used elsewhere.
//!
//! Route-change & interruption resilience (e.g. AirPods pulled away by iPhone):
//! - Subscribes to `AVAudioSessionInterruptionNotification`,
//!   `AVAudioSessionRouteChangeNotification`,
//!   `AVAudioEngineConfigurationChangeNotification`, and
//!   `AVAudioSessionMediaServicesWereResetNotification`.
//! - When AirPods disconnect (`OldDeviceUnavailable`) or an interruption begins,
//!   flags an immediate pause request so the UI never pretends to play.
//! - Keeps the `rodio` `DynamicMixer` behind an `Arc<Mutex<...>>` so rebuilding
//!   `AVAudioEngine` / `AVAudioSourceNode` and re-activating `AVAudioSession` on
//!   user Play resumes cleanly from the exact playback position.

use block2::RcBlock;
use objc2::{
    AnyThread,
    msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, ProtocolObject},
};
use objc2_avf_audio::{
    AVAudioEngine, AVAudioEngineConfigurationChangeNotification, AVAudioFormat, AVAudioFrameCount,
    AVAudioSession, AVAudioSessionActivationOptions, AVAudioSessionCategoryOptions,
    AVAudioSessionCategoryPlayback, AVAudioSessionInterruptionNotification,
    AVAudioSessionInterruptionType, AVAudioSessionInterruptionTypeKey,
    AVAudioSessionMediaServicesWereResetNotification, AVAudioSessionModeDefault,
    AVAudioSessionRouteChangeNotification, AVAudioSessionRouteChangeReason,
    AVAudioSessionRouteChangeReasonKey, AVAudioSessionRouteSharingPolicy, AVAudioSourceNode,
};
use objc2_core_audio_types::{AudioBuffer, AudioBufferList, AudioTimeStamp};
use objc2_foundation::{
    NSError, NSNotification, NSNotificationCenter, NSNotificationName, NSNumber, NSObjectProtocol,
    NSString,
};
use rodio::{
    Sink,
    dynamic_mixer::{DynamicMixer, DynamicMixerController, mixer},
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::{self, NonNull},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

const CHANNELS: u16 = 2;
const RATE: u32 = 48_000;
const LONG_FORM_ACTIVATE_TIMEOUT: Duration = Duration::from_secs(6);

struct WatchAudioEvents {
    /// Set when the OS took audio away (AirPods pulled by iPhone, interruption began, etc.)
    /// so the audio loop immediately pauses the sink and syncs UI state.
    pause_requested: AtomicBool,
    /// Set whenever session/engine state changed and must be re-verified before playing.
    needs_restart: AtomicBool,
    /// Set when `AVAudioEngine` should be cleanly torn down and recreated.
    needs_rebuild: AtomicBool,
    /// True while inside an active `AVAudioSessionInterruptionTypeBegan` window.
    interrupted: AtomicBool,
}

impl WatchAudioEvents {
    fn new() -> Self {
        Self {
            pause_requested: AtomicBool::new(false),
            needs_restart: AtomicBool::new(false),
            needs_rebuild: AtomicBool::new(false),
            interrupted: AtomicBool::new(false),
        }
    }
}

/// The running watchOS output. Lives on the `enji-audio` thread.
pub struct Output {
    controller: Arc<DynamicMixerController<f32>>,
    mixer: Arc<Mutex<DynamicMixer<f32>>>,
    muted: Arc<AtomicBool>,
    events: Arc<WatchAudioEvents>,
    engine: Retained<AVAudioEngine>,
    _source: Retained<AVAudioSourceNode>,
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl Drop for Output {
    fn drop(&mut self) {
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

fn activate_session() -> bool {
    let outcome = catch_unwind(AssertUnwindSafe(|| unsafe {
        let session = AVAudioSession::sharedInstance();
        let mut long_form_ok = false;
        if let (Some(category), Some(mode)) =
            (AVAudioSessionCategoryPlayback, AVAudioSessionModeDefault)
            && session
                .setCategory_mode_routeSharingPolicy_options_error(
                    category,
                    mode,
                    AVAudioSessionRouteSharingPolicy::LongFormAudio,
                    AVAudioSessionCategoryOptions::empty(),
                )
                .is_ok()
        {
            let (tx, rx) = mpsc::channel::<bool>();
            let tx = Arc::new(Mutex::new(Some(tx)));
            let completion = RcBlock::new(move |activated: Bool, _err: *mut NSError| {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    if let Some(sender) = tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        let _ = sender.send(activated.as_bool());
                    }
                }));
            });
            session.activateWithOptions_completionHandler(
                AVAudioSessionActivationOptions::empty(),
                &completion,
            );
            long_form_ok = rx
                .recv_timeout(LONG_FORM_ACTIVATE_TIMEOUT)
                .unwrap_or(false);
        }
        if long_form_ok {
            return true;
        }
        if let Some(category) = AVAudioSessionCategoryPlayback {
            let _ = session.setCategory_error(category);
        }
        session.setActive_error(true).is_ok()
    }));
    outcome.unwrap_or(false)
}

fn build_engine(
    mixer: Arc<Mutex<DynamicMixer<f32>>>,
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
                        if !is_muted && let Ok(mut mix) = mixer.try_lock() {
                            for i in 0..frames {
                                let l = mix.next().unwrap_or(0.0);
                                let r = mix.next().unwrap_or(0.0);
                                if l != 0.0 || r != 0.0 {
                                    silent = false;
                                }
                                left[i] = l;
                                right[i] = r;
                            }
                        } else {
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
                        if !is_muted && let Ok(mut mix) = mixer.try_lock() {
                            for frame in out.chunks_exact_mut(ch) {
                                let l = mix.next().unwrap_or(0.0);
                                let r = mix.next().unwrap_or(0.0);
                                if l != 0.0 || r != 0.0 {
                                    silent = false;
                                }
                                if ch >= 2 {
                                    frame[0] = l;
                                    frame[1] = r;
                                    frame[2..].fill(0.0);
                                } else {
                                    frame[0] = (l + r) * 0.5;
                                }
                            }
                        } else {
                            out.fill(0.0);
                        }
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
        engine.prepare();
    }
    Ok((engine, source_node))
}

fn register_observers(
    events: &Arc<WatchAudioEvents>,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>> {
    let mut tokens = Vec::new();
    let center = NSNotificationCenter::defaultCenter();

    // 1. AVAudioSessionInterruptionNotification (calls, Siri, iPhone taking over audio focus)
    if let Some(name) = unsafe { AVAudioSessionInterruptionNotification } {
        let ev = Arc::clone(events);
        let wake_cb = Arc::clone(&wake);
        let block = RcBlock::new(move |note: NonNull<NSNotification>| {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let note_ref = unsafe { note.as_ref() };
                let kind = notification_uint(note_ref, unsafe { AVAudioSessionInterruptionTypeKey });
                if kind == Some(AVAudioSessionInterruptionType::Began.0) {
                    ev.interrupted.store(true, Ordering::Release);
                    ev.pause_requested.store(true, Ordering::Release);
                    ev.needs_restart.store(true, Ordering::Release);
                    wake_cb();
                } else if kind == Some(AVAudioSessionInterruptionType::Ended.0) {
                    ev.interrupted.store(false, Ordering::Release);
                    ev.needs_restart.store(true, Ordering::Release);
                    wake_cb();
                }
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
                        ev.pause_requested.store(true, Ordering::Release);
                        ev.needs_restart.store(true, Ordering::Release);
                        ev.needs_rebuild.store(true, Ordering::Release);
                    }
                    _ => {
                        ev.needs_restart.store(true, Ordering::Release);
                        ev.needs_rebuild.store(true, Ordering::Release);
                    }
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
                ev.needs_restart.store(true, Ordering::Release);
                ev.needs_rebuild.store(true, Ordering::Release);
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
                ev.pause_requested.store(true, Ordering::Release);
                ev.needs_restart.store(true, Ordering::Release);
                ev.needs_rebuild.store(true, Ordering::Release);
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
    /// The name of the device the sound plays on right now (watch speaker
    /// or a connected Bluetooth set), for the player's device button.
    pub fn route_name() -> String {
        let outcome = catch_unwind(AssertUnwindSafe(|| unsafe {
            let session = AVAudioSession::sharedInstance();
            let route: Retained<AnyObject> = msg_send![&*session, currentRoute];
            let outputs: Retained<AnyObject> = msg_send![&*route, outputs];
            let count: usize = msg_send![&*outputs, count];
            if count == 0 {
                return String::from("手表扬声器");
            }
            let first: *mut AnyObject = msg_send![&*outputs, objectAtIndex: 0usize];
            let name: *mut NSString = msg_send![first, name];
            if name.is_null() {
                String::from("手表扬声器")
            } else {
                (&*name).to_string()
            }
        }));
        outcome.unwrap_or_else(|_| String::from("输出设备"))
    }
}

impl Output {
    pub fn open_watch(wake: impl Fn() + Send + Sync + 'static) -> Result<Output, String> {
        let (controller, source) = mixer::<f32>(CHANNELS, RATE);
        let mixer = Arc::new(Mutex::new(source));
        let muted = Arc::new(AtomicBool::new(false));
        let events = Arc::new(WatchAudioEvents::new());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);

        // Configure session before building the engine; even if AirPods aren't
        // connected yet at launch, keep the Output alive so the user can tap
        // Play once headphones/speaker are ready.
        let session_ok = activate_session();
        let (engine, source_node) = build_engine(Arc::clone(&mixer), Arc::clone(&muted))?;
        let started = if session_ok {
            unsafe { engine.startAndReturnError().is_ok() }
        } else {
            false
        };
        if !started {
            events.needs_restart.store(true, Ordering::Release);
        }

        let observers = register_observers(&events, wake);

        Ok(Output {
            controller,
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
        let (sink, queue) = Sink::new_idle();
        self.controller.add(queue);
        Ok(sink)
    }

    /// Tear down the old `AVAudioEngine` and spin up a fresh one attached to the
    /// exact same `rodio` mixer, preserving the playing song and its position.
    pub fn rebuild_engine(&mut self) -> Result<(), String> {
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
        self.events.needs_restart.store(false, Ordering::Release);
        self.events.needs_rebuild.store(false, Ordering::Release);
        Ok(())
    }

    /// Re-activate `AVAudioSession` and ensure `AVAudioEngine` is genuinely
    /// running, rebuilding it if a route/configuration/interruption broke it.
    pub fn wake(&mut self) -> bool {
        let needs_rebuild = self.events.needs_rebuild.load(Ordering::Acquire);
        let needs_restart = self.events.needs_restart.load(Ordering::Acquire);
        let running = unsafe { self.engine.isRunning() };

        if running && !needs_restart && !needs_rebuild {
            return true;
        }

        // Always re-activate AVAudioSession when waking from pause, route loss,
        // or AirPods being reclaimed from iPhone.
        let session_ok = activate_session();
        if !session_ok {
            self.events.needs_restart.store(true, Ordering::Release);
            self.events.needs_rebuild.store(true, Ordering::Release);
            return false;
        }

        if needs_rebuild {
            return self.rebuild_engine().is_ok();
        }

        let started = unsafe {
            self.engine.prepare();
            self.engine.startAndReturnError().is_ok()
        };
        if started && unsafe { self.engine.isRunning() } {
            self.events.needs_restart.store(false, Ordering::Release);
            return true;
        }

        // Fallback: full engine rebuild if in-place start failed.
        self.rebuild_engine().is_ok()
    }

    /// Pause the `AVAudioEngine` while playback is paused or ended to save battery
    /// and reflect the paused state to watchOS.
    pub fn rest(&mut self) {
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

    /// Consume any pending OS-initiated pause request (e.g. AirPods stolen by iPhone).
    pub fn take_pause_request(&self) -> bool {
        self.events.pause_requested.swap(false, Ordering::AcqRel)
    }

    /// True if an OS route/config/interruption event requires restarting/rebuilding.
    pub fn is_broken(&self) -> bool {
        let running = unsafe { self.engine.isRunning() };
        !running
            || self.events.needs_restart.load(Ordering::Acquire)
            || self.events.needs_rebuild.load(Ordering::Acquire)
    }

    /// True when the audio hardware engine is actually pulling samples right now.
    pub fn is_engine_running(&self) -> bool {
        unsafe { self.engine.isRunning() }
    }

    pub fn is_interrupted(&self) -> bool {
        self.events.interrupted.load(Ordering::Acquire)
    }
}
