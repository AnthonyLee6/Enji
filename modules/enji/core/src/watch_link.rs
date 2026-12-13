//! The link between the iPhone and the watch over WatchConnectivity. The
//! phone signs in, picks the sound quality and cleans the watch's cache
//! from its own large screen; the watch applies what arrives, so nobody
//! scans a QR code on the small one.
//!
//! - The phone sends its configuration as the application context, which
//!   watchOS delivers whenever the watch app next opens.
//! - Cache listing and cleaning go as messages with replies, so the phone
//!   sees what the watch holds right now.
//!
//! Payloads are JSON strings under the `enji` key of the dictionaries
//! WatchConnectivity carries. `WCSession` is reached through the runtime
//! (`class!` / `msg_send!`), the way `watchos-http` reaches NSURLSession:
//! no framework needs to be linked for that.

#[cfg(any(target_os = "watchos", target_os = "ios"))]
mod imp {
    use block2::RcBlock;
    use objc2::{
        define_class, msg_send, AnyThread, ClassType,
        rc::Retained,
        runtime::{AnyObject, Bool, Class, NSObject, NSObjectProtocol},
    };
    use objc2_foundation::{NSDictionary, NSError, NSString};
    use std::{
        collections::VecDeque,
        ptr::{self, NonNull},
        sync::{
            Mutex, OnceLock,
            mpsc::{channel, Sender},
        },
        time::Duration,
    };

    /// The key both sides put their JSON under.
    fn payload_key() -> Retained<NSString> {
        NSString::from_str("enji")
    }

    fn to_nsdict(json: &str) -> Retained<NSDictionary<NSString, AnyObject>> {
        let key = payload_key();
        let value = NSString::from_str(json);
        let value: Retained<AnyObject> = unsafe { Retained::cast(value) };
        unsafe { NSDictionary::from_slices(&[&*key], &[&*value]) }
    }

    fn from_nsdict(dict: &NSDictionary<NSString, AnyObject>) -> Option<String> {
        let value = dict.objectForKey(&payload_key())?;
        let text = value.downcast::<NSString>().ok()?;
        Some(text.to_string())
    }

    /// Read the payload out of a dictionary that arrived as `AnyObject`
    /// (a watch reply), without needing a downcast target for the
    /// dictionary's generic parameters.
    fn payload_of_any(any: &AnyObject) -> Option<String> {
        let key = payload_key();
        let value: Option<Retained<AnyObject>> = unsafe { msg_send![any, objectForKey: &*key] };
        let text = value?.downcast::<NSString>().ok()?;
        Some(text.to_string())
    }

    /// Configuration the phone pushed, waiting for the worker to apply.
    pub(super) static PENDING: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
    /// The delegate, kept alive for the session's lifetime.
    static DELEGATE: OnceLock<Retained<LinkDelegate>> = OnceLock::new();
    /// Where the next `sendMessage` reply goes.
    static REPLY: Mutex<Option<Sender<String>>> = Mutex::new(None);

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "EnjiWatchLinkDelegate"]
        struct LinkDelegate;

        unsafe impl NSObjectProtocol for LinkDelegate {}

        impl LinkDelegate {
            #[unsafe(method(session:activationDidCompleteWithState:error:))]
            unsafe fn activation_did_complete(
                &self,
                _session: *mut AnyObject,
                _state: isize,
                _error: *mut NSError,
            ) {
                // Activation needs nothing from us; the session is ready.
            }

            #[cfg(target_os = "ios")]
            #[unsafe(method(sessionDidBecomeInactive:))]
            unsafe fn did_become_inactive(&self, _session: *mut AnyObject) {}

            #[cfg(target_os = "ios")]
            #[unsafe(method(sessionDidDeactivate:))]
            unsafe fn did_deactivate(&self, _session: *mut AnyObject) {
                // Hand the session back to the new watch after a switch.
                if let Some(session) = session_of() {
                    let _: () = unsafe { msg_send![&*session, activateSession] };
                }
            }

            #[unsafe(method(session:didReceiveApplicationContext:))]
            unsafe fn did_receive_context(
                &self,
                _session: *mut AnyObject,
                context: *mut NSDictionary<NSString, AnyObject>,
            ) {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if context.is_null() {
                        return;
                    }
                    if let Some(json) = from_nsdict(unsafe { &*context }) {
                        PENDING
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push_back(json);
                    }
                }));
            }

            // Only the watch answers phone messages; the phone reads its
            // replies through the block it passed with the request.
            #[cfg(target_os = "watchos")]
            #[unsafe(method(session:didReceiveMessage:replyHandler:))]
            unsafe fn did_receive_message(
                &self,
                _session: *mut AnyObject,
                message: *mut NSDictionary<NSString, AnyObject>,
                reply: &block2::DynBlock<dyn Fn(*mut NSDictionary<NSString, AnyObject>)>,
            ) {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let answer = if message.is_null() {
                        None
                    } else {
                        from_nsdict(unsafe { &*message })
                    };
                    let answer = answer.as_deref().map(super::watch::answer).unwrap_or_else(|| String::from("{}"));
                    let dict = to_nsdict(&answer);
                    unsafe { reply.call((ptr::from_ref(&*dict).cast_mut(),)) };
                }));
            }
        }
    );

    /// WatchConnectivity must be linked, or dyld never loads the framework
    /// and the `WCSession` class is absent at runtime (the engine panicked
    /// with "class WCSession could not be found" without this).
    #[link(name = "WatchConnectivity", kind = "framework")]
    unsafe extern "C" {}

    /// The session class, or `None` where the framework is absent
    /// (never a panic: the app must open regardless).
    fn wc_class() -> Option<&'static Class> {
        use std::ffi::CString;
        let name = CString::new("WCSession").ok()?;
        #[allow(unused_unsafe)]
        unsafe { Class::get(&name) }
    }

    fn session_of() -> Option<Retained<NSObject>> {
        let session: Retained<NSObject> = unsafe { msg_send![wc_class()?, defaultSession] };
        Some(session)
    }

    /// Whether this device can link to its counterpart at all.
    pub fn supported() -> bool {
        let Some(cls) = wc_class() else { return false };
        let supported: Bool = unsafe { msg_send![cls, isSupported] };
        supported.as_bool()
    }

    /// Activate the session once; later calls change nothing.
    pub fn activate() {
        if !supported() || DELEGATE.get().is_some() {
            return;
        }
        let allocated = LinkDelegate::alloc().set_ivars(());
        let delegate: Retained<LinkDelegate> = unsafe { msg_send![super(allocated), init] };
        let Some(session) = session_of() else { return };
        unsafe {
            let _: () = msg_send![&*session, setDelegate: &*delegate];
            let _: () = msg_send![&*session, activateSession];
        }
        let _ = DELEGATE.set(delegate);
    }

    /// The phone pushes its configuration as the application context; the
    /// watch picks it up whenever it opens next. The watch never calls
    /// this, but it stays compiled everywhere the link exists.
    #[allow(dead_code)]
    pub fn push_context(json: &str) -> Result<(), String> {
        activate();
        let Some(session) = session_of() else {
            return Err(String::from("此设备没有手表连接"));
        };
        let dict = to_nsdict(json);
        let mut error: *mut NSError = ptr::null_mut();
        let ok: Bool = unsafe {
            msg_send![&*session, updateApplicationContext: &*dict, error: &mut error]
        };
        if ok.as_bool() {
            Ok(())
        } else if error.is_null() {
            Err(String::from("无法写入同步数据"))
        } else {
            Err(format!("无法同步到手表（{:?}）", unsafe { &*error }.code()))
        }
    }

    /// A message with a reply, for cache listing and cleaning: the watch
    /// answers with what it did. As `push_context`, compiled everywhere.
    #[allow(dead_code)]
    pub fn send_request(json: &str, wait: Duration) -> Result<String, String> {
        activate();
        let (tx, rx) = channel::<String>();
        *REPLY.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
        let dict = to_nsdict(json);
        // The blocks may outlive this call if no answer ever comes; a small
        // leak per request is the price of not racing their release.
        let block = RcBlock::new(move |reply: NonNull<AnyObject>, _error: NonNull<NSError>| {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let any: &AnyObject = unsafe { reply.as_ref() };
                let text = payload_of_any(any).unwrap_or_else(|| String::from("{}"));
                if let Some(sender) = REPLY.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let _ = sender.send(text);
                }
            }));
        });
        let err_block = RcBlock::new(move |_error: NonNull<NSError>| {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Some(sender) = REPLY.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let _ = sender.send(String::from("{\"error\":\"watch unreachable\"}"));
                }
            }));
        });
        let Some(session) = session_of() else {
            return Err(String::from("此设备没有手表连接"));
        };
        // `sendMessage:replyHandler:errorHandler:` answers nothing itself;
        // the outcome arrives through one of the two blocks.
        let _: () = unsafe {
            msg_send![&*session, sendMessage: &*dict, replyHandler: &*block, errorHandler: &*err_block]
        };
        let answer = rx
            .recv_timeout(wait)
            .map_err(|_| String::from("手表没有应答：请在手表上打开 Enji 再试"))?;
        if answer.contains("\"error\"") {
            return Err(String::from("联系不上手表：请在手表上打开 Enji 再试"));
        }
        Ok(answer)
    }

    /// The next configuration the phone pushed, for the worker to apply.
    #[cfg(target_os = "watchos")]
    pub fn take_pending() -> Option<String> {
        PENDING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
    }

    /// Hand a JSON payload from the phone to the module's answer, for tests.
    #[cfg(target_os = "watchos")]
    pub fn handle_for_tests(json: &str) -> String {
        super::watch::answer(json)
    }
}

/// A stub for hosts without a counterpart: nothing to link to.
#[cfg(not(any(target_os = "watchos", target_os = "ios")))]
mod imp {
    pub fn supported() -> bool {
        false
    }
    pub fn activate() {}
    pub fn push_context(_json: &str) -> Result<(), String> {
        Err(String::from("此平台没有手表连接"))
    }
    pub fn send_request(_json: &str, _wait: std::time::Duration) -> Result<String, String> {
        Err(String::from("此平台没有手表连接"))
    }
    pub fn take_pending() -> Option<String> {
        None
    }
}

pub use imp::*;

/// The watch side's answers to the phone, shared by context and messages:
/// configuration goes to the worker through the pending queue; cache
/// listing and cleaning run right here, keeping the file that plays.
#[cfg(target_os = "watchos")]
mod watch {
    use super::imp::PENDING;
    use crate::{audio_cache, store};
    use serde_json::{json, Value};

    /// What the watch answers a phone request with.
    pub fn answer(payload: &str) -> String {
        let request: Value = serde_json::from_str(payload).unwrap_or(Value::Null);
        match request["kind"].as_str() {
            Some("config") => {
                if let Some(config) = request.get("config").and_then(|config| config.as_object()) {
                    PENDING
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push_back(Value::Object(config.clone()).to_string());
                }
                json!({ "ok": true }).to_string()
            }
            Some("cache_list") => {
                let limit = audio_cache::parse_limit(store::settings()["cache_limit"].as_str().unwrap_or(""));
                let snapshot = audio_cache::measure(&limit);
                let rows = audio_cache::list_audio()
                    .into_iter()
                    .map(|track| {
                        json!({
                            "key": track.key,
                            "bytes": track.bytes,
                            "modified": track.modified,
                        })
                    })
                    .collect::<Vec<_>>();
                json!({
                    "ok": true,
                    "used": snapshot.used_bytes,
                    "configured": snapshot.configured_bytes,
                    "rows": rows,
                })
                .to_string()
            }
            Some("cache_delete") => {
                let keys = request["keys"]
                    .as_array()
                    .map(|all| {
                        all.iter()
                            .filter_map(|key| key.as_str().map(String::from))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let all = request["all"].as_bool().unwrap_or(false);
                let protected = audio_cache::playing_marker();
                if all {
                    let limit = audio_cache::parse_limit(store::settings()["cache_limit"].as_str().unwrap_or(""));
                    let snapshot = audio_cache::clear_unprotected(&limit, protected.as_deref());
                    json!({ "ok": true, "freed": snapshot.used_bytes, "cleared": true }).to_string()
                } else {
                    let freed = audio_cache::delete_tracks(&keys, protected.as_deref());
                    json!({ "ok": true, "freed": freed, "cleared": false }).to_string()
                }
            }
            _ => json!({ "error": "unknown kind" }).to_string(),
        }
    }
}
