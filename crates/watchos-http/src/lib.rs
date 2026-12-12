//! Native `NSURLSession` HTTP transport for physical Apple Watch (`watchOS`).
//!
//! Per Apple Technical Note TN3135 ("Low-level networking on watchOS"), watchOS
//! blocks BSD sockets on real hardware (`ENETDOWN`), which breaks Rust's
//! `reqwest` / `hyper` / `tokio` TCP connectors even though they appear to work
//! in the watchOS Simulator. Routing HTTP(S) through Foundation's `NSURLSession`
//! works over Bluetooth companion relay, Wi-Fi, and Cellular on real devices.

#![cfg_attr(not(target_os = "watchos"), allow(dead_code, unused_imports))]

#[cfg(target_os = "watchos")]
mod imp {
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
        sync::{Arc, Mutex, OnceLock},
        time::Duration,
    };
    use tokio::sync::{mpsc, oneshot};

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
        finished: bool,
    }

    impl Drop for StreamCancelGuard {
        fn drop(&mut self) {
            if !self.finished {
                self.task.cancel();
                self.session.invalidateAndCancel();
            } else {
                self.session.finishTasksAndInvalidate();
            }
        }
    }

    pub struct StreamingResponse {
        pub head: ResponseHead,
        rx: mpsc::UnboundedReceiver<Result<Vec<u8>, String>>,
        guard: StreamCancelGuard,
    }

    impl StreamingResponse {
        pub async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, String> {
            match self.rx.recv().await {
                Some(Ok(chunk)) => Ok(Some(chunk)),
                Some(Err(err)) => {
                    self.guard.finished = true;
                    Err(err)
                }
                None => {
                    self.guard.finished = true;
                    Ok(None)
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
        task: Retained<NSURLSessionDataTask>,
        disarmed: bool,
    }

    impl Drop for BufferedTaskGuard {
        fn drop(&mut self) {
            if !self.disarmed {
                self.task.cancel();
            }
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
        config.setTimeoutIntervalForRequest(timeout.map_or(25.0, |t| t.as_secs_f64().max(1.0)));
        config.setTimeoutIntervalForResource(resource_timeout);
        config
    }

    fn shared_session() -> &'static Retained<NSURLSession> {
        static SESSION: OnceLock<Retained<NSURLSession>> = OnceLock::new();
        SESSION.get_or_init(|| {
            // Wait through Bluetooth/Wi-Fi -> standalone cellular handoff, but cap
            // total resource wait so API calls never hang indefinitely offline.
            let config = make_session_config(Some(Duration::from_secs(20)), 35.0);
            NSURLSession::sessionWithConfiguration(&config)
        })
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
            req.setTimeoutInterval(t.as_secs_f64().max(1.0));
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
    ) -> Result<(BufferedTaskGuard, oneshot::Receiver<Result<BufferedResponse, String>>), String> {
        let req = build_request(method, url, headers, body, timeout)?;
        let fallback_url = url.to_string();

        let (tx, rx) = oneshot::channel::<Result<BufferedResponse, String>>();
        let tx = Arc::new(Mutex::new(Some(tx)));

        let handler = RcBlock::new(
            move |data: *mut NSData, resp: *mut NSURLResponse, err: *mut NSError| {
                let result = if !err.is_null() {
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
                                unsafe { &*data }.to_vec()
                            };
                            Ok(BufferedResponse { head, body: bytes })
                        }
                        Err(e) => Err(e),
                    }
                };
                if let Some(sender) = tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let _ = sender.send(result);
                }
            },
        );

        let task = unsafe { shared_session().dataTaskWithRequest_completionHandler(&req, &handler) };
        let guard = BufferedTaskGuard {
            task: task.clone(),
            disarmed: false,
        };
        task.resume();
        Ok((guard, rx))
    }

    /// Execute an HTTP(S) request and buffer the complete response body in memory.
    /// Retries once on transient cellular handoff drops (NSURLErrorNetworkConnectionLost / TimedOut).
    pub async fn send_buffered(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout: Option<Duration>,
    ) -> Result<BufferedResponse, String> {
        for attempt in 0..2 {
            let (mut guard, rx) = start_buffered(method, url, headers, body, timeout)?;
            let outcome = rx
                .await
                .map_err(|_| String::from("NSURLSession completion channel closed"))?;
            guard.disarmed = true;
            match outcome {
                Ok(resp) => return Ok(resp),
                Err(err)
                    if attempt == 0
                        && (err.contains("code -1005") || err.contains("code -1001")) =>
                {
                    tokio::time::sleep(Duration::from_millis(350)).await;
                }
                Err(err) => return Err(err),
            }
        }
        unreachable!()
    }

    struct StreamIvars {
        fallback_url: String,
        head_tx: Mutex<Option<oneshot::Sender<Result<ResponseHead, String>>>>,
        chunk_tx: Mutex<Option<mpsc::UnboundedSender<Result<Vec<u8>, String>>>>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[ivars = StreamIvars]
        struct StreamDelegate;

        unsafe impl NSObjectProtocol for StreamDelegate {}

        unsafe impl NSURLSessionDelegate for StreamDelegate {}

        unsafe impl NSURLSessionTaskDelegate for StreamDelegate {
            #[unsafe(method(URLSession:task:didCompleteWithError:))]
            fn __did_complete(
                &self,
                session: &NSURLSession,
                _task: &NSURLSessionTask,
                error: Option<&NSError>,
            ) {
                let ivars = self.ivars();
                if let Some(err) = error {
                    let msg = format_ns_error(err);
                    if let Some(tx) = ivars.head_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        let _ = tx.send(Err(msg.clone()));
                    }
                    if let Some(tx) = ivars.chunk_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        let _ = tx.send(Err(msg));
                    }
                } else {
                    if let Some(tx) = ivars.head_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        let _ = tx.send(Err(String::from("stream ended before HTTP response headers")));
                    }
                    // Dropping the sender signals EOF cleanly to `rx.recv().await`.
                    let _ = ivars.chunk_tx.lock().unwrap_or_else(|e| e.into_inner()).take();
                }
                session.finishTasksAndInvalidate();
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
                let ivars = self.ivars();
                let parsed = parse_response_head(response, &ivars.fallback_url);
                let allow = parsed.is_ok();
                if let Some(tx) = ivars.head_tx.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    let _ = tx.send(parsed);
                }
                let disp = if allow {
                    NSURLSessionResponseDisposition::Allow
                } else {
                    NSURLSessionResponseDisposition::Cancel
                };
                completion_handler.call((disp,));
            }

            #[unsafe(method(URLSession:dataTask:didReceiveData:))]
            fn __did_receive_data(
                &self,
                session: &NSURLSession,
                data_task: &NSURLSessionDataTask,
                data: &NSData,
            ) {
                let bytes = data.to_vec();
                if bytes.is_empty() {
                    return;
                }
                let ivars = self.ivars();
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
            }
        }
    );

    impl StreamDelegate {
        fn new(
            fallback_url: String,
            head_tx: oneshot::Sender<Result<ResponseHead, String>>,
            chunk_tx: mpsc::UnboundedSender<Result<Vec<u8>, String>>,
        ) -> Retained<Self> {
            let this = Self::alloc().set_ivars(StreamIvars {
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
        let config = make_session_config(timeout.or(Some(Duration::from_secs(30))), 600.0);

        let (head_tx, head_rx) = oneshot::channel::<Result<ResponseHead, String>>();
        let (chunk_tx, chunk_rx) = mpsc::unbounded_channel::<Result<Vec<u8>, String>>();
        let delegate = StreamDelegate::new(url.to_string(), head_tx, chunk_tx);
        let proto: &ProtocolObject<dyn NSURLSessionDelegate> = ProtocolObject::from_ref(&*delegate);

        let session = unsafe {
            NSURLSession::sessionWithConfiguration_delegate_delegateQueue(&config, Some(proto), None)
        };
        let task = session.dataTaskWithRequest(&req);
        let guard = StreamCancelGuard {
            session,
            task: task.clone(),
            finished: false,
        };
        task.resume();
        Ok((guard, head_rx, chunk_rx))
    }

    /// Execute an HTTP(S) request and stream response chunks as they arrive.
    pub async fn send_streaming(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout: Option<Duration>,
    ) -> Result<StreamingResponse, String> {
        let (guard, head_rx, chunk_rx) = start_streaming(method, url, headers, body, timeout)?;
        let head = head_rx
            .await
            .map_err(|_| String::from("NSURLSession stream closed before response headers"))??;

        Ok(StreamingResponse {
            head,
            rx: chunk_rx,
            guard,
        })
    }
}

#[cfg(target_os = "watchos")]
pub use imp::{BufferedResponse, ResponseHead, StreamingResponse, send_buffered, send_streaming};
