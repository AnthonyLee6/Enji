//! Platform HTTP client: `reqwest` everywhere except `watchOS`, where Apple's
//! TN3135 blocks BSD sockets on physical hardware and requests must go through
//! Foundation's `NSURLSession`.

#[cfg(not(target_os = "watchos"))]
pub use reqwest::{Client, ClientBuilder, Error, RequestBuilder, Response, StatusCode, Url, header};

#[cfg(target_os = "watchos")]
mod watchos {
    use bytes::Bytes;
    pub use reqwest::{StatusCode, Url, header};
    use serde::Serialize;
    use std::{fmt, time::Duration};
    use watchos_http::StreamingResponse;

    #[derive(Debug, Clone)]
    pub struct Error(String);

    impl Error {
        pub fn without_url(self) -> Self {
            self
        }
    }

    impl fmt::Display for Error {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(&self.0)
        }
    }

    impl std::error::Error for Error {}

    #[derive(Clone, Default)]
    pub struct Client {
        user_agent: Option<String>,
        default_timeout: Option<Duration>,
    }

    #[derive(Default)]
    pub struct ClientBuilder {
        user_agent: Option<String>,
        timeout: Option<Duration>,
    }

    impl Client {
        pub fn builder() -> ClientBuilder {
            ClientBuilder::default()
        }

        pub fn get(&self, url: impl AsRef<str>) -> RequestBuilder {
            self.request("GET", url)
        }

        pub fn post(&self, url: impl AsRef<str>) -> RequestBuilder {
            self.request("POST", url)
        }

        fn request(&self, method: &'static str, url: impl AsRef<str>) -> RequestBuilder {
            let mut headers = Vec::new();
            if let Some(ua) = &self.user_agent {
                headers.push(("User-Agent".to_string(), ua.clone()));
            }
            RequestBuilder {
                method,
                url: url.as_ref().to_string(),
                headers,
                body: None,
                timeout: self.default_timeout,
                build_error: None,
            }
        }
    }

    impl ClientBuilder {
        pub fn user_agent(mut self, value: impl Into<String>) -> Self {
            self.user_agent = Some(value.into());
            self
        }

        pub fn connect_timeout(mut self, timeout: Duration) -> Self {
            if self.timeout.is_none() {
                self.timeout = Some(timeout.max(Duration::from_secs(10)));
            }
            self
        }

        pub fn timeout(mut self, timeout: Duration) -> Self {
            self.timeout = Some(timeout);
            self
        }

        pub fn build(self) -> Result<Client, Error> {
            Ok(Client {
                user_agent: self.user_agent,
                default_timeout: self.timeout,
            })
        }
    }

    pub struct RequestBuilder {
        method: &'static str,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
        timeout: Option<Duration>,
        build_error: Option<String>,
    }

    impl RequestBuilder {
        pub fn header(mut self, key: impl AsRef<str>, value: impl AsRef<str>) -> Self {
            let k = key.as_ref();
            self.headers.retain(|(existing, _)| !existing.eq_ignore_ascii_case(k));
            self.headers.push((k.to_string(), value.as_ref().to_string()));
            self
        }

        pub fn timeout(mut self, timeout: Duration) -> Self {
            self.timeout = Some(timeout);
            self
        }

        pub fn form<T: Serialize + ?Sized>(mut self, form: &T) -> Self {
            match serde_urlencoded::to_string(form) {
                Ok(encoded) => {
                    self.body = Some(encoded.into_bytes());
                    self = self.header("Content-Type", "application/x-www-form-urlencoded");
                }
                Err(e) => {
                    self.build_error = Some(e.to_string());
                }
            }
            self
        }

        pub async fn send(self) -> Result<Response, Error> {
            if let Some(err) = self.build_error {
                return Err(Error(err));
            }
            let stream = watchos_http::send_streaming(
                self.method,
                &self.url,
                &self.headers,
                self.body.as_deref(),
                self.timeout,
            )
            .await
            .map_err(Error)?;

            let status = StatusCode::from_u16(stream.head.status)
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            let final_url = Url::parse(&stream.head.final_url)
                .or_else(|_| Url::parse(&self.url))
                .unwrap_or_else(|_| Url::parse("https://music.163.com/").expect("valid fallback url"));

            let mut header_map = header::HeaderMap::new();
            for (k, v) in &stream.head.headers {
                if let (Ok(name), Ok(val)) = (
                    header::HeaderName::from_bytes(k.as_bytes()),
                    header::HeaderValue::from_str(v),
                ) {
                    header_map.append(name, val);
                }
            }

            Ok(Response {
                status,
                url: final_url,
                headers: header_map,
                content_length: stream.head.content_length,
                stream,
            })
        }
    }

    pub struct Response {
        status: StatusCode,
        url: Url,
        headers: header::HeaderMap,
        content_length: Option<u64>,
        stream: StreamingResponse,
    }

    impl Response {
        pub fn suspend(&self) { self.stream.suspend(); }
        pub fn resume(&self) { self.stream.resume(); }

        pub fn status(&self) -> StatusCode {
            self.status
        }

        pub fn headers(&self) -> &header::HeaderMap {
            &self.headers
        }

        pub fn url(&self) -> &Url {
            &self.url
        }

        pub fn content_length(&self) -> Option<u64> {
            self.content_length.or_else(|| {
                self.headers
                    .get(header::CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
            })
        }

        pub fn error_for_status(self) -> Result<Self, Error> {
            if self.status.is_client_error() || self.status.is_server_error() {
                Err(Error(format!("HTTP status {}", self.status)))
            } else {
                Ok(self)
            }
        }

        pub async fn chunk(&mut self) -> Result<Option<Bytes>, Error> {
            match self.stream.next_chunk().await {
                Ok(Some(v)) => Ok(Some(Bytes::from(v))),
                Ok(None) => Ok(None),
                Err(e) => Err(Error(e)),
            }
        }

        pub async fn bytes(self) -> Result<Bytes, Error> {
            self.stream
                .collect_bytes()
                .await
                .map(Bytes::from)
                .map_err(Error)
        }

        pub async fn text(self) -> Result<String, Error> {
            let data = self.bytes().await?;
            Ok(String::from_utf8_lossy(&data).into_owned())
        }
    }
}

#[cfg(target_os = "watchos")]
pub use watchos::{Client, ClientBuilder, Error, RequestBuilder, Response, StatusCode, Url, header};
