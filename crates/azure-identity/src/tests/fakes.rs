//! What stands in for Azure.

use std::ffi::OsStr;
use std::io;
use std::process::{ExitStatus, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use azure_core::http::headers::Headers;
use azure_core::http::{
    AsyncRawResponse, ClientOptions, HttpClient, Request, StatusCode, Transport,
};
use azure_identity::Executor;

/// The token of all fakes. No error and no `Debug` can have it.
pub const TOKEN: &str = "a-very-private-token";
pub const SCOPE: &str = "https://cognitiveservices.azure.com/.default";
pub const TENANT: &str = "11111111-2222-3333-4444-555555555555";
pub const OTHER_TENANT: &str = "66666666-2222-3333-4444-555555555555";

/// Gives this answer for each command.
#[derive(Debug)]
pub struct FakeProgram {
    is_good: bool,
    text: String,
    time: Duration,
    pub commands: Mutex<Vec<String>>,
}

impl FakeProgram {
    /// A signed-in `az`, whose token is good for this time.
    pub fn signed_in(time: Duration) -> Arc<Self> {
        let end = (SystemTime::now() + time)
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap();
        let text = format!(
            r#"{{"accessToken": "{TOKEN}", "expires_on": {}, "tokenType": "Bearer"}}"#,
            end.as_secs()
        );
        Self::new(true, &text)
    }

    pub fn failing(text: &str) -> Arc<Self> {
        Self::new(false, text)
    }

    pub fn new(is_good: bool, text: &str) -> Arc<Self> {
        Arc::new(Self {
            is_good,
            text: text.to_owned(),
            time: Duration::ZERO,
            commands: Mutex::default(),
        })
    }

    pub fn slow(time: Duration) -> Arc<Self> {
        Arc::new(Self {
            is_good: true,
            text: String::new(),
            time,
            commands: Mutex::default(),
        })
    }

    pub fn runs(&self) -> usize {
        self.commands.lock().unwrap().len()
    }
}

#[async_trait::async_trait]
impl Executor for FakeProgram {
    async fn run(&self, program: &OsStr, arguments: &[&OsStr]) -> io::Result<Output> {
        let words = std::iter::once(program).chain(arguments.iter().copied());
        let command: Vec<_> = words.map(OsStr::to_string_lossy).collect();
        self.commands.lock().unwrap().push(command.join(" "));
        // The time also lets other callers come before the answer.
        tokio::time::sleep(self.time.max(Duration::from_millis(5))).await;
        let text = self.text.clone().into_bytes();
        let (stdout, stderr) = if self.is_good {
            (text, Vec::new())
        } else {
            (Vec::new(), text)
        };
        Ok(Output {
            status: status(self.is_good),
            stdout,
            stderr,
        })
    }
}

#[cfg(unix)]
fn status(is_good: bool) -> ExitStatus {
    use std::os::unix::process::ExitStatusExt as _;
    ExitStatus::from_raw(if is_good { 0 } else { 256 })
}

#[cfg(windows)]
fn status(is_good: bool) -> ExitStatus {
    use std::os::windows::process::ExitStatusExt as _;
    ExitStatus::from_raw(u32::from(!is_good))
}

/// A service that gives this answer for each request.
#[derive(Debug)]
pub struct FakeService {
    status: StatusCode,
    text: String,
    pub requests: Mutex<Vec<(String, String)>>,
}

impl FakeService {
    pub fn new(status: StatusCode, text: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            status,
            text: text.into(),
            requests: Mutex::default(),
        })
    }

    pub fn good() -> Arc<Self> {
        let text =
            format!(r#"{{"access_token": "{TOKEN}", "expires_in": 3600, "token_type": "Bearer"}}"#);
        Self::new(StatusCode::Ok, text)
    }

    pub fn http(self: &Arc<Self>) -> ClientOptions {
        let client: Arc<dyn HttpClient> = Arc::<Self>::clone(self);
        ClientOptions {
            transport: Some(Transport::new(client)),
            ..ClientOptions::default()
        }
    }

    /// The address and the body of the last request.
    pub fn last(&self) -> (String, String) {
        self.requests.lock().unwrap().last().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl HttpClient for FakeService {
    async fn execute_request(&self, request: &Request) -> azure_core::Result<AsyncRawResponse> {
        let body = match request.body() {
            azure_core::http::Body::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
            azure_core::http::Body::SeekableStream(_) => String::new(),
        };
        let request = (request.url().to_string(), body);
        self.requests.lock().unwrap().push(request);
        let text = self.text.clone().into_bytes();
        Ok(AsyncRawResponse::from_bytes(
            self.status,
            Headers::new(),
            text,
        ))
    }
}

/// A credential of the official library that a program made itself.
#[derive(Debug, Default)]
pub struct OwnCredential(pub AtomicUsize);

#[async_trait::async_trait]
impl azure_core::credentials::TokenCredential for OwnCredential {
    async fn get_token(
        &self,
        _: &[&str],
        _: Option<azure_core::credentials::TokenRequestOptions<'_>>,
    ) -> azure_core::Result<azure_core::credentials::AccessToken> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let end = SystemTime::now() + Duration::from_hours(1);
        Ok(azure_core::credentials::AccessToken::new(TOKEN, end.into()))
    }
}
