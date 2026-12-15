//! Native `NSURLSession` HTTP transport for physical Apple Watch (`watchOS`).
//!
//! Per Apple Technical Note TN3135 ("Low-level networking on watchOS"), watchOS
//! blocks BSD sockets on real hardware (`ENETDOWN`), which breaks Rust's
//! `reqwest` / `hyper` / `tokio` TCP connectors even though they appear to work
//! in the watchOS Simulator. Routing HTTP(S) through Foundation's `NSURLSession`
//! works over Bluetooth companion relay, Wi-Fi, and Cellular on real devices.
//!
//! Crash-safety & network-transition hardening:
//! - Every Objective-C callback / delegate method wraps its body in
//!   `std::panic::catch_unwind` so no Rust panic can unwind across FFI.
//! - Empty `NSData` payloads are checked via `length() == 0` before copying.
//! - `URLSession:didBecomeInvalidWithError:` is implemented so abrupt system
//!   invalidation during Wi-Fi/Cellular/BT handoffs cleanly wakes waiters.
//! - Transient network-switch errors retry automatically on a fresh ephemeral
//!   `NSURLSession` to avoid wedged keep-alive socket pools.
//! - Hard `tokio::time::timeout` guards prevent indefinite hangs if Foundation
//!   drops a callback during a network teardown.

#![cfg_attr(not(target_os = "watchos"), allow(dead_code, unused_imports))]

/// Returns true for `NSURLErrorDomain` codes commonly observed on Apple Watch
/// while handing off between Bluetooth companion relay, Wi-Fi, and Cellular.
pub fn is_transient_network_error(err: &str) -> bool {
    const TRANSIENT_CODES: [&str; 8] = [
        "code -1001", // NSURLErrorTimedOut
        "code -1003", // NSURLErrorCannotFindHost (transient DNS handoff)
        "code -1004", // NSURLErrorCannotConnectToHost
        "code -1005", // NSURLErrorNetworkConnectionLost
        "code -1009", // NSURLErrorNotConnectedToInternet (brief switch dip)
        "code -1020", // NSURLErrorDataNotAllowed (brief cellular attach)
        "code -1200", // NSURLErrorSecureConnectionFailed (TLS mid-switch)
        "code -1006", // NSURLErrorDNSLookupFailed
    ];
    TRANSIENT_CODES.iter().any(|code| err.contains(code))
}

/// Returns true when `NSURLSession` reports explicit task cancellation (`-999`).
pub fn is_cancelled_error(err: &str) -> bool {
    err.contains("code -999")
}

// The URLSession delegate cannot wait for the decoder or filesystem. Stop
// asking for bytes at the high watermark. Allow in-flight callbacks, but fail
// explicitly on a runaway producer so the consumer can resume at its offset.
#[derive(Default)]
struct StreamBudget {
    bytes: usize,
    chunks: usize,
    throttled: bool,
    parked: bool,
}

impl StreamBudget {
    fn push(&mut self, size: usize) -> bool {
        if self.chunks >= 256 || size > 2 * 1024 * 1024 - self.bytes {
            return false;
        }
        self.chunks += 1;
        self.bytes += size;
        self.throttled |= self.bytes >= 256 * 1024 || self.chunks >= 32;
        true
    }

    fn drain(&mut self, size: usize) {
        self.bytes -= size;
        self.chunks -= 1;
        if self.bytes <= 64 * 1024 && self.chunks <= 8 {
            self.throttled = false;
        }
    }

    fn paused(&self) -> bool { self.parked || self.throttled }
}

#[cfg(target_os = "watchos")]
mod imp {
    use super::StreamBudget;
    use super::{is_cancelled_error, is_transient_network_error};
    use block2::{DynBlock, RcBlock};
    use objc2::{
        AnyThread, DefinedClass, Message, define_class, msg_send,
        rc::Retained,
        runtime::ProtocolObject,
    };
    use objc2_foundation::{
        NSData, NSDictionary, NSError, NSHTTPCookie, NSHTTPCookieAcceptPolicy, NSHTTPURLResponse,
        NSMutableURLRequest, NSObject, NSObjectProtocol, NSString, NSURL, NSURLResponse,
        NSURLSession, NSURLSessionConfiguration, NSURLSessionDataDelegate, NSURLSessionDataTask,
        NSURLSessionDelegate, NSURLSessionResponseDisposition, NSURLSessionTask,
        NSURLSessionTaskDelegate,
    };
    use std::{
        collections::HashSet,
        panic::{AssertUnwindSafe, catch_unwind},
        sync::{Arc, Mutex, OnceLock},
        time::Duration,
    };
    use tokio::sync::{mpsc, oneshot};

    const BUFFERED_HARD_TIMEOUT: Duration = Duration::from_secs(36);
    const STREAM_HEAD_HARD_TIMEOUT: Duration = Duration::from_secs(36);
    const STREAM_CHUNK_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
    const RETRY_DELAYS_MS: [u64; 2] = [350, 900];

    #[derive(Debug, Clone)]
    pub struct ResponseHead {
        pub status: u16,
        pub final_url: String,
        pub content_length: Option<u64>,
        pub headers: Vec<(String, String)>,
        pub set_cookies: Vec<String>,
    }

    #[derive(Debug, Clone)]
    pub struct BufferedResponse {
        pub head: ResponseHead,
        pub body: Vec<u8>,
    }

    struct StreamCancelGuard {
        session: Retained<NSURLSession>,
        task: Retained<NSURLSessionDataTask>,
        budget: Arc<Mutex<StreamBudget>>,
        finished: bool,
    }

    // Serialize task state transitions with accounting. Prefetch parking
    // and queue backpressure must never resume each other's suspension.
    fn update_budget<T>(
        budget: &Mutex<StreamBudget>,
        task: &NSURLSessionDataTask,
        change: impl FnOnce(&mut StreamBudget) -> T,
    ) -> T {
        let mut state = budget.lock().unwrap_or_else(|e| e.into_inner());
        let was = state.paused();
        let result = change(&mut state);
        if was != state.paused() {
            if was { task.resume(); } else { task.suspend(); }
        }
        result
    }

    impl Drop for StreamCancelGuard {
        fn drop(&mut self) {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if !self.finished {
                    self.task.cancel();
                    self.session.invalidateAndCancel();
                } else {
                    self.session.finishTasksAndInvalidate();
                }
            }));
        }
    }

    pub struct StreamingResponse {
        pub head: ResponseHead,
        rx: mpsc::UnboundedReceiver<Result<Vec<u8>, String>>,
        guard: StreamCancelGuard,
    }

    impl StreamingResponse {
        /// Park a single in-flight prefetch after the first audio bytes.
        /// Dropping the response cancels it even if the task is suspended.
        pub fn suspend(&self) {
            if !self.guard.finished {
                update_budget(&self.guard.budget, &self.guard.task, |s| s.parked = true);
            }
        }

        pub fn resume(&self) {
            if !self.guard.finished {
                update_budget(&self.guard.budget, &self.guard.task, |s| s.parked = false);
            }
        }

        pub async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, String> {
            match tokio::time::timeout(STREAM_CHUNK_IDLE_TIMEOUT, self.rx.recv()).await {
                Ok(Some(Ok(chunk))) => {
                    update_budget(&self.guard.budget, &self.guard.task, |s| s.drain(chunk.len()));
                    Ok(Some(chunk))
                }
                Ok(Some(Err(err))) => {
                    self.guard.finished = true;
                    Err(err)
                }
                Ok(None) => {
                    self.guard.finished = true;
                    Ok(None)
                }
                Err(_) => {
                    self.guard.finished = false;
                    Err(String::from("网络流读取超时（code -1001）"))
                }
            }
        }

        pub async fn collect_bytes(mut self) -> Result<Vec<u8>, String> {
            let cap = self.head.content_length.unwrap_or(0).min(16 * 1024 * 1024) as usize;
            let mut out = Vec::with_capacity(cap);
            while let Some(chunk) = self.next_chunk().await? {
                out.extend_from_slice(&chunk);
            }
            Ok(out)
        }
    }

    struct BufferedTaskGuard {
        /// Some when this request owns a dedicated fresh session (used on retries).
        owned_session: Option<Retained<NSURLSession>>,
        task: Retained<NSURLSessionDataTask>,
        disarmed: bool,
    }

    impl Drop for BufferedTaskGuard {
        fn drop(&mut self) {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                if !self.disarmed {
                    self.task.cancel();
                    if let Some(session) = &self.owned_session {
                        session.invalidateAndCancel();
                    }
                } else if let Some(session) = &self.owned_session {
                    session.finishTasksAndInvalidate();
                }
            }));
        }
    }

    fn make_session_config(
        timeout: Option<Duration>,
        resource_timeout: f64,
    ) -> Retained<NSURLSessionConfiguration> {
        let config = NSURLSessionConfiguration::ephemeralSessionConfiguration();
        config.setHTTPShouldSetCookies(false);
        config.setHTTPCookieAcceptPolicy(NSHTTPCookieAcceptPolicy::Never);
        config.setAllowsCellularAccess(true);
        config.setAllowsExpensiveNetworkAccess(true);
        config.setAllowsConstrainedNetworkAccess(true);
        config.setWaitsForConnectivity(true);
        config.setTimeoutIntervalForRequest(timeout.map_or(20.0, |t| t.as_secs_f64().clamp(2.0, 30.0)));
        config.setTimeoutIntervalForResource(resource_timeout);
        config
    }

    fn shared_session() -> &'static Retained<NSURLSession> {
        static SESSION: OnceLock<Retained<NSURLSession>> = OnceLock::new();
        SESSION.get_or_init(|| {
            // Wait through Bluetooth/Wi-Fi -> standalone cellular handoff, but cap
            // total resource wait so API calls never hang indefinitely offline.
            let config = make_session_config(Some(Duration::from_secs(18)), 32.0);
            NSURLSession::sessionWithConfiguration(&config)
        })
    }

    fn fresh_buffered_session(timeout: Option<Duration>) -> Retained<NSURLSession> {
        let req_timeout = timeout.unwrap_or(Duration::from_secs(18));
        let res_timeout = req_timeout.as_secs_f64().clamp(12.0, 32.0);
        let config = make_session_config(Some(req_timeout), res_timeout);
        NSURLSession::sessionWithConfiguration(&config)
    }

    fn nsdata_to_vec_safe(data: &NSData) -> Vec<u8> {
        if data.length() == 0 {
            return Vec::new();
        }
        data.to_vec()
    }

    fn build_request(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout: Option<Duration>,
    ) -> Result<Retained<NSMutableURLRequest>, String> {
        let ns_url_str = NSString::from_str(url);
        let ns_url = NSURL::URLWithString(&ns_url_str)
            .ok_or_else(|| format!("invalid URL: {url}"))?;
        let req = NSMutableURLRequest::requestWithURL(&ns_url);
        req.setHTTPMethod(&NSString::from_str(method));
        req.setHTTPShouldHandleCookies(false);
        if let Some(t) = timeout {
            req.setTimeoutInterval(t.as_secs_f64().clamp(2.0, 60.0));
        }

        let mut seen = HashSet::new();
        for (name, value) in headers {
            let key_ns = NSString::from_str(name);
            let val_ns = NSString::from_str(value);
            if seen.insert(name.to_ascii_lowercase()) {
                req.setValue_forHTTPHeaderField(Some(&val_ns), &key_ns);
            } else {
                req.addValue_forHTTPHeaderField(&val_ns, &key_ns);
            }
        }

        if let Some(bytes) = body
            && !bytes.is_empty()
        {
            let ns_data = NSData::with_bytes(bytes);
            req.setHTTPBody(Some(&ns_data));
        }

        Ok(req)
    }

    fn parse_response_head(response: &NSURLResponse, fallback_url: &str) -> Result<ResponseHead, String> {
        let http_resp = response
            .retain()
            .downcast::<NSHTTPURLResponse>()
            .map_err(|_| String::from("non-HTTP response from NSURLSession"))?;

        let status = http_resp.statusCode().clamp(0, u16::MAX as isize) as u16;
        let ns_final_url = http_resp.URL();
        let final_url = ns_final_url
            .as_ref()
            .and_then(|u| u.absoluteString())
            .map(|s| s.to_string())
            .unwrap_or_else(|| fallback_url.to_string());

        let expected = http_resp.expectedContentLength();
        let content_length = if expected >= 0 {
            Some(expected as u64)
        } else {
            None
        };

        let raw_headers = http_resp.allHeaderFields();
        let (raw_keys, raw_vals) = raw_headers.to_vecs();

        let mut headers = Vec::with_capacity(raw_keys.len());
        let mut str_pairs: Vec<(Retained<NSString>, Retained<NSString>)> =
            Vec::with_capacity(raw_keys.len());

        for (k, v) in raw_keys.into_iter().zip(raw_vals.into_iter()) {
            if let (Ok(ks), Ok(vs)) = (k.downcast::<NSString>(), v.downcast::<NSString>()) {
                headers.push((ks.to_string(), vs.to_string()));
                str_pairs.push((ks, vs));
            }
        }

        let mut set_cookies = Vec::new();
        let cookie_url = ns_final_url
            .or_else(|| NSURL::URLWithString(&NSString::from_str(fallback_url)));
        if let Some(url_for_cookies) = cookie_url
            && !str_pairs.is_empty()
        {
            let key_refs: Vec<&NSString> = str_pairs.iter().map(|(k, _)| &**k).collect();
            let val_refs: Vec<&NSString> = str_pairs.iter().map(|(_, v)| &**v).collect();
            let typed_dict: Retained<NSDictionary<NSString, NSString>> =
                NSDictionary::from_slices(&key_refs, &val_refs);
            let parsed =
                NSHTTPCookie::cookiesWithResponseHeaderFields_forURL(&typed_dict, &url_for_cookies);
            for cookie in parsed.to_vec() {
                set_cookies.push(format!("{}={}", cookie.name(), cookie.value()));
            }
        }

        if set_cookies.is_empty() {
            for (k, v) in &headers {
                if k.eq_ignore_ascii_case("set-cookie") && !v.is_empty() {
                    set_cookies.push(v.clone());
                }
            }
        }

        Ok(ResponseHead {
            status,
            final_url,
            content_length,
            headers,
            set_cookies,
        })
    }

    fn format_ns_error(err: &NSError) -> String {
        format!(
            "{} ({} code {})",
            err.localizedDescription(),
            err.domain(),
            err.code()
        )
    }

    fn start_buffered(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout: Option<Duration>,
        use_fresh_session: bool,
    ) -> Result<(BufferedTaskGuard, oneshot::Receiver<Result<BufferedResponse, String>>), String> {
        let req = build_request(method, url, headers, body, timeout)?;
        let fallback_url = url.to_string();

        let (tx, rx) = oneshot::channel::<Result<BufferedResponse, String>>();
        let tx = Arc::new(Mutex::new(Some(tx)));

        let handler = RcBlock::new(
            move |data: *mut NSData, resp: *mut NSURLResponse, err: *mut NSError| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    if !err.is_null() {
                        let err_ref = unsafe { &*err };
                        Err(format_ns_error(err_ref))
                    } else if resp.is_null() {
                        Err(String::from("NSURLSession returned neither response nor error"))
                    } else {
                        let resp_ref = unsafe { &*resp };
                        match parse_response_head(resp_ref, &fallback_url) {
                            Ok(head) => {
                                let bytes = if data.is_null() {
                                    Vec::new()
                                } else {
                                    nsdata_to_vec_safe(unsafe { &*data })
                                };
                                Ok(BufferedResponse { head, body: bytes })
                            }
                            Err(e) => Err(e),
                        }
                    }
                }));
                let result = match outcome {
                    Ok(res) => res,
                    Err(_) => Err(String::from("NSURLSession 回调发生内部异常")),
                };
                if let Some(sender) = tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let _ = sender.send(result);
                }
            },
        );

        let owned_session = if use_fresh_session {
            Some(fresh_buffered_session(timeout))
        } else {
            None
        };
        let session_ref: &NSURLSession = owned_session
            .as_deref()
            .unwrap_or_else(|| &**shared_session());
        let task = unsafe { session_ref.dataTaskWithRequest_completionHandler(&req, &handler) };
        let guard = BufferedTaskGuard {
            owned_session,
            task: task.clone(),
            disarmed: false,
        };
        task.resume();
        Ok((guard, rx))
    }

    /// Execute an HTTP(S) request and buffer the complete response body in memory.
    /// Automatically retries on transient watchOS network-switch errors using a
    /// fresh ephemeral `NSURLSession` to bypass stale Wi-Fi/Cellular socket pools.
    pub async fn send_buffered(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout: Option<Duration>,
    ) -> Result<BufferedResponse, String> {
        let mut last_err = String::from("网络请求失败");
        let hard_timeout = timeout
            .map(|t| t.saturating_add(Duration::from_secs(8)).min(BUFFERED_HARD_TIMEOUT))
            .unwrap_or(BUFFERED_HARD_TIMEOUT);

        for attempt in 0..=RETRY_DELAYS_MS.len() {
            let use_fresh = attempt > 0;
            let (mut guard, rx) =
                start_buffered(method, url, headers, body, timeout, use_fresh)?;
            let outcome = match tokio::time::timeout(hard_timeout, rx).await {
                Ok(Ok(res)) => {
                    guard.disarmed = true;
                    res
                }
                Ok(Err(_)) => Err(String::from("网络连接已中断（code -1005）")),
                Err(_) => Err(String::from("网络请求超时（code -1001）")),
            };
            match outcome {
                Ok(resp) => return Ok(resp),
                Err(err) => {
                    if is_cancelled_error(&err) {
                        return Err(err);
                    }
                    last_err = err;
                    if let Some(&delay_ms) = RETRY_DELAYS_MS.get(attempt)
                        && is_transient_network_error(&last_err)
                    {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        continue;
                    }
                    return Err(last_err);
                }
            }
        }
        Err(last_err)
    }

    struct StreamIvars {
        budget: Arc<Mutex<StreamBudget>>,
        fallback_url: String,
        head_tx: Mutex<Option<oneshot::Sender<Result<ResponseHead, String>>>>,
        chunk_tx: Mutex<Option<mpsc::UnboundedSender<Result<Vec<u8>, String>>>>,
    }

    impl StreamIvars {
        fn finish_with_error(&self, msg: String) {
            if let Some(tx) = self.head_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(Err(msg.clone()));
            }
            if let Some(tx) = self.chunk_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                let _ = tx.send(Err(msg));
            }
        }
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[ivars = StreamIvars]
        struct StreamDelegate;

        unsafe impl NSObjectProtocol for StreamDelegate {}

        unsafe impl NSURLSessionDelegate for StreamDelegate {
            #[unsafe(method(URLSession:didBecomeInvalidWithError:))]
            fn __did_become_invalid(
                &self,
                _session: &NSURLSession,
                error: Option<&NSError>,
            ) {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    let msg = error
                        .map(format_ns_error)
                        .unwrap_or_else(|| String::from("网络会话已重置（code -1005）"));
                    self.ivars().finish_with_error(msg);
                }));
            }
        }

        unsafe impl NSURLSessionTaskDelegate for StreamDelegate {
            #[unsafe(method(URLSession:task:didCompleteWithError:))]
            fn __did_complete(
                &self,
                session: &NSURLSession,
                _task: &NSURLSessionTask,
                error: Option<&NSError>,
            ) {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    let ivars = self.ivars();
                    if let Some(err) = error {
                        ivars.finish_with_error(format_ns_error(err));
                    } else {
                        if let Some(tx) = ivars.head_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                            let _ = tx.send(Err(String::from("stream ended before HTTP response headers")));
                        }
                        // Dropping the sender signals EOF cleanly to `rx.recv().await`.
                        let _ = ivars.chunk_tx.lock().unwrap_or_else(|e| e.into_inner()).take();
                    }
                    session.finishTasksAndInvalidate();
                }));
            }
        }

        unsafe impl NSURLSessionDataDelegate for StreamDelegate {
            #[unsafe(method(URLSession:dataTask:didReceiveResponse:completionHandler:))]
            unsafe fn __did_receive_response(
                &self,
                _session: &NSURLSession,
                _data_task: &NSURLSessionDataTask,
                response: &NSURLResponse,
                completion_handler: &DynBlock<dyn Fn(NSURLSessionResponseDisposition)>,
            ) {
                let disp = catch_unwind(AssertUnwindSafe(|| {
                    let ivars = self.ivars();
                    let parsed = parse_response_head(response, &ivars.fallback_url);
                    let allow = parsed.is_ok();
                    if let Some(tx) = ivars.head_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        let _ = tx.send(parsed);
                    }
                    if allow {
                        NSURLSessionResponseDisposition::Allow
                    } else {
                        NSURLSessionResponseDisposition::Cancel
                    }
                }))
                .unwrap_or(NSURLSessionResponseDisposition::Cancel);
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    completion_handler.call((disp,));
                }));
            }

            #[unsafe(method(URLSession:dataTask:didReceiveData:))]
            fn __did_receive_data(
                &self,
                session: &NSURLSession,
                data_task: &NSURLSessionDataTask,
                data: &NSData,
            ) {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    let size = data.length();
                    if size == 0 {
                        return;
                    }
                    let ivars = self.ivars();
                    if !update_budget(&ivars.budget, data_task, |s| s.push(size)) {
                        ivars.finish_with_error("网络接收缓冲已满（code -1005）".to_owned());
                        data_task.cancel();
                        session.invalidateAndCancel();
                        return;
                    }
                    let bytes = nsdata_to_vec_safe(data);
                    let keep_going = {
                        let guard = ivars.chunk_tx.lock().unwrap_or_else(|e| e.into_inner());
                        match guard.as_ref() {
                            Some(tx) => tx.send(Ok(bytes)).is_ok(),
                            None => false,
                        }
                    };
                    if !keep_going {
                        data_task.cancel();
                        session.invalidateAndCancel();
                    }
                }));
            }
        }
    );

    impl StreamDelegate {
        fn new(
            budget: Arc<Mutex<StreamBudget>>,
            fallback_url: String,
            head_tx: oneshot::Sender<Result<ResponseHead, String>>,
            chunk_tx: mpsc::UnboundedSender<Result<Vec<u8>, String>>,
        ) -> Retained<Self> {
            let this = Self::alloc().set_ivars(StreamIvars {
                budget,
                fallback_url,
                head_tx: Mutex::new(Some(head_tx)),
                chunk_tx: Mutex::new(Some(chunk_tx)),
            });
            unsafe { msg_send![super(this), init] }
        }
    }

    fn start_streaming(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout: Option<Duration>,
    ) -> Result<
        (
            StreamCancelGuard,
            oneshot::Receiver<Result<ResponseHead, String>>,
            mpsc::UnboundedReceiver<Result<Vec<u8>, String>>,
        ),
        String,
    > {
        let req = build_request(method, url, headers, body, timeout)?;
        let config = make_session_config(timeout.or(Some(Duration::from_secs(24))), 360.0);

        let (head_tx, head_rx) = oneshot::channel::<Result<ResponseHead, String>>();
        let (chunk_tx, chunk_rx) = mpsc::unbounded_channel::<Result<Vec<u8>, String>>();
        let budget = Arc::new(Mutex::new(StreamBudget::default()));
        let delegate = StreamDelegate::new(budget.clone(), url.to_string(), head_tx, chunk_tx);
        let proto: &ProtocolObject<dyn NSURLSessionDelegate> = ProtocolObject::from_ref(&*delegate);

        let session = unsafe {
            NSURLSession::sessionWithConfiguration_delegate_delegateQueue(&config, Some(proto), None)
        };
        let task = session.dataTaskWithRequest(&req);
        let guard = StreamCancelGuard {
            budget,
            session,
            task: task.clone(),
            finished: false,
        };
        task.resume();
        Ok((guard, head_rx, chunk_rx))
    }

    /// Execute an HTTP(S) request and stream response chunks as they arrive.
    /// Automatically retries initial connection establishment on transient
    /// watchOS network-switch errors with a fresh ephemeral session each time.
    pub async fn send_streaming(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout: Option<Duration>,
    ) -> Result<StreamingResponse, String> {
        let mut last_err = String::from("网络流连接失败");
        let hard_timeout = timeout
            .map(|t| t.saturating_add(Duration::from_secs(8)).min(STREAM_HEAD_HARD_TIMEOUT))
            .unwrap_or(STREAM_HEAD_HARD_TIMEOUT);

        for attempt in 0..=RETRY_DELAYS_MS.len() {
            let (guard, head_rx, chunk_rx) =
                start_streaming(method, url, headers, body, timeout)?;
            let head_res = match tokio::time::timeout(hard_timeout, head_rx).await {
                Ok(Ok(res)) => res,
                Ok(Err(_)) => Err(String::from("网络流在响应前中断（code -1005）")),
                Err(_) => Err(String::from("网络流连接超时（code -1001）")),
            };
            match head_res {
                Ok(head) => {
                    return Ok(StreamingResponse {
                        head,
                        rx: chunk_rx,
                        guard,
                    });
                }
                Err(err) => {
                    drop(guard);
                    if is_cancelled_error(&err) {
                        return Err(err);
                    }
                    last_err = err;
                    if let Some(&delay_ms) = RETRY_DELAYS_MS.get(attempt)
                        && is_transient_network_error(&last_err)
                    {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        continue;
                    }
                    return Err(last_err);
                }
            }
        }
        Err(last_err)
    }
}

#[cfg(target_os = "watchos")]
pub use imp::{BufferedResponse, ResponseHead, StreamingResponse, send_buffered, send_streaming};

#[cfg(test)]
mod tests {
    use super::{is_cancelled_error, is_transient_network_error};

    #[test]
    fn watch_stream_backpressure_and_prefetch_are_independent() {
        let mut flow = super::StreamBudget::default();
        for _ in 0..1000 {
            for _ in 0..16 { assert!(flow.push(16 * 1024)); }
            assert!(flow.paused());
            flow.parked = true;
            for _ in 0..12 { flow.drain(16 * 1024); }
            assert!(flow.paused());
            flow.parked = false;
            assert!(!flow.paused());
            for _ in 0..4 { flow.drain(16 * 1024); }
        }
        assert_eq!((flow.bytes, flow.chunks), (0, 0));
        assert!(flow.push(2 * 1024 * 1024));
        assert!(!flow.push(1));
        flow.drain(2 * 1024 * 1024);
        assert!(!flow.push(usize::MAX));
        for _ in 0..256 { assert!(flow.push(1)); }
        assert!(!flow.push(1));
        assert!(flow.paused());
    }

    #[test]
    fn classifies_watchos_network_switch_errors_correctly() {
        for err in [
            "The network connection was lost. (NSURLErrorDomain code -1005)",
            "The request timed out. (NSURLErrorDomain code -1001)",
            "The Internet connection appears to be offline. (NSURLErrorDomain code -1009)",
            "A server with the specified hostname could not be found. (NSURLErrorDomain code -1003)",
            "Could not connect to the server. (NSURLErrorDomain code -1004)",
            "A data connection is not currently allowed. (NSURLErrorDomain code -1020)",
            "An SSL error has occurred (NSURLErrorDomain code -1200)",
        ] {
            assert!(is_transient_network_error(err), "expected transient: {err}");
            assert!(!is_cancelled_error(err));
        }
        assert!(is_cancelled_error("cancelled (NSURLErrorDomain code -999)"));
        assert!(!is_transient_network_error("cancelled (NSURLErrorDomain code -999)"));
        assert!(!is_transient_network_error("HTTP status 404 Not Found"));
    }
}
