//! Talks to Azure Content Understanding.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result, ServiceFacts};
use agent_framework_transport::{Transport, TransportErrorKind, TransportRequest};
use bytes::Bytes;
use http::header::{CONTENT_TYPE, RETRY_AFTER};
use http::{HeaderMap, HeaderValue, Method, StatusCode};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::time::sleep;

use crate::AnalysisResult;

/// The version of the service that the client asks for. It is the one of the Python library.
pub const API_VERSION: &str = "2026-06-01-preview";
/// The most bytes of an answer. The result of a long document has the place of each word.
const LONGEST_ANSWER: usize = 256 * 1024 * 1024;
/// The time between two questions, when the service names no time.
const STEP: Duration = Duration::from_secs(3);
const SHORTEST_STEP: Duration = Duration::from_millis(500);
const LONGEST_STEP: Duration = Duration::from_secs(30);
/// How many times a request is sent when the service has no time for it.
const STARTS: u32 = 3;
/// A person waits for the start, so the client does not wait longer than this to send a file again.
const LONGEST_START_WAIT: Duration = Duration::from_secs(10);
/// How many questions in a row can fail before the client gives up.
const FAILED_QUESTIONS: u32 = 10;
/// The most letters of a message of the service.
const LONGEST_MESSAGE: usize = 500;
pub(crate) const PATH: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Talks to the service. A copy uses the same connections, and they close with the last copy.
#[derive(Clone)]
pub struct ContentUnderstandingClient {
    transport: Arc<dyn Transport>,
    api_version: Arc<str>,
}

/// The file of an analysis.
#[derive(Clone)]
pub enum Source {
    /// The service loads the file from this address.
    Url(String),
    /// The file itself.
    Bytes {
        /// The bytes of the file.
        data: Bytes,
        /// Its media type.
        media_type: String,
    },
}

/// An analysis that runs at the service. Keep its text, and another program can wait for the same analysis.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Operation(String);

impl Operation {
    /// The analysis with this id.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id at the service.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.0
    }
}

/// What the service said about a failure. It is a detail of the error, see [`Error::detail`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ServiceFailure {
    /// The HTTP status, when the request itself failed.
    pub status: Option<StatusCode>,
    /// The name of the problem, for example `InvalidRequest`.
    pub code: Option<String>,
}

/// A failure, and what the client can do about it.
struct Failure {
    error: Error,
    /// The same request can work later.
    is_passing: bool,
    wait: Option<Duration>,
}

impl Failure {
    fn can_start_again(&self) -> bool {
        self.is_passing && self.wait.is_none_or(|wait| wait <= LONGEST_START_WAIT)
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self {
            error,
            is_passing: false,
            wait: None,
        }
    }
}

#[derive(Deserialize)]
struct ErrorAnswer {
    error: Option<ServiceError>,
}

#[derive(Deserialize)]
struct ServiceError {
    code: Option<String>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct StatusAnswer {
    #[serde(default)]
    status: String,
    result: Option<AnalysisResult>,
    error: Option<ServiceError>,
}

enum Progress {
    Done(AnalysisResult),
    Running(Option<Duration>),
}

impl ContentUnderstandingClient {
    /// Sends with a transport of your program. Its address is the endpoint of the resource, and it adds the credential.
    pub fn new(transport: impl Transport + 'static) -> Self {
        Self {
            transport: Arc::new(transport),
            api_version: API_VERSION.into(),
        }
    }

    /// Asks for another version of the service.
    #[must_use]
    pub fn with_api_version(mut self, version: impl Into<Arc<str>>) -> Self {
        self.api_version = version.into();
        self
    }

    /// Starts an analysis. The range names pages (`1-3,5`) or milliseconds of a sound or a video.
    ///
    /// When the service has no time, the request is sent again.
    ///
    /// # Errors
    ///
    /// The service did not answer, or it refused the file.
    pub async fn start(
        &self,
        analyzer: &str,
        source: &Source,
        range: Option<&str>,
    ) -> Result<Operation> {
        let action = match source {
            Source::Url(_) => "analyze",
            Source::Bytes { .. } => "analyzeBinary",
        };
        let mut path = format!(
            "contentunderstanding/analyzers/{}:{action}?stringEncoding=codePoint&api-version={}",
            utf8_percent_encode(analyzer, PATH),
            utf8_percent_encode(&self.api_version, PATH),
        );
        let (body, media_type) = match source {
            Source::Url(url) => {
                let mut input = json!({"url": url});
                if let (Some(range), Some(input)) = (range, input.as_object_mut()) {
                    input.insert("range".to_owned(), range.into());
                }
                let body = json!({"inputs": [input]}).to_string();
                (Bytes::from(body), "application/json")
            }
            Source::Bytes { data, media_type } => {
                if let Some(range) = range {
                    path.push_str("&range=");
                    path.extend(utf8_percent_encode(range, PATH));
                }
                (data.clone(), media_type.as_str())
            }
        };
        let media_type = HeaderValue::from_str(media_type).map_err(|_| {
            let text = "The media type of the file has letters that are not possible.";
            Error::new(ErrorKind::InvalidValue, text)
        })?;
        let mut request = TransportRequest::new(Method::POST, path, body);
        request.headers.insert(CONTENT_TYPE, media_type);
        let mut tries = 1;
        let (headers, _) = loop {
            let failure = match self.send(request.clone()).await {
                Ok(answer) => break answer,
                Err(failure) if failure.can_start_again() && tries < STARTS => failure,
                Err(failure) => return Err(failure.error),
            };
            sleep(step(
                failure.wait.or(Some(Duration::from_secs(tries.into()))),
            ))
            .await;
            tries += 1;
        };
        let place = headers.get("operation-location");
        let place = place.and_then(|place| place.to_str().ok());
        let operation = place.and_then(operation_of).ok_or_else(|| {
            failed("Azure Content Understanding did not say where the result will be.")
        })?;
        Ok(operation)
    }

    /// Waits for the result. Drop the future to stop: the analysis goes on at the service, and you can wait for it again.
    ///
    /// # Errors
    ///
    /// The analysis failed, the service does not know it, or it did not answer many times in a row.
    pub async fn wait(&self, operation: &Operation) -> Result<AnalysisResult> {
        let mut failures = 0;
        loop {
            let wait = match self.look(operation).await {
                Ok(Progress::Done(result)) => return Ok(result),
                Ok(Progress::Running(wait)) => {
                    failures = 0;
                    wait
                }
                Err(failure) if failure.is_passing && failures < FAILED_QUESTIONS => {
                    failures += 1;
                    failure.wait
                }
                Err(failure) => return Err(failure.error),
            };
            sleep(step(wait)).await;
        }
    }

    async fn look(&self, operation: &Operation) -> Result<Progress, Failure> {
        let id = operation.id();
        // The id can come from a stored session. It must not lead to another address of the service.
        let is_letter = |letter: u8| letter.is_ascii_alphanumeric() || b"-_.".contains(&letter);
        if !id.bytes().all(is_letter) || id.trim_matches('.').is_empty() {
            let text = "The id of the analysis is not one of Azure Content Understanding.";
            return Err(Error::new(ErrorKind::InvalidValue, text).into());
        }
        let version = utf8_percent_encode(&self.api_version, PATH);
        let path = format!("contentunderstanding/analyzerResults/{id}?api-version={version}");
        let request = TransportRequest::new(Method::GET, path, Bytes::new());
        let (headers, body) = self.send(request).await?;
        let answer: StatusAnswer = read(&body)?;
        match answer.status.to_ascii_lowercase().as_str() {
            "succeeded" => Ok(Progress::Done(answer.result.unwrap_or_default())),
            "failed" | "canceled" | "cancelled" => {
                let text = "The analysis failed at Azure Content Understanding";
                Err(refused(text, None, answer.error).into())
            }
            "" => {
                Err(failed("Azure Content Understanding did not say how the analysis is.").into())
            }
            _ => Ok(Progress::Running(retry_after(&headers))),
        }
    }

    async fn send(&self, request: TransportRequest) -> Result<(HeaderMap, Bytes), Failure> {
        let is_question = request.method == Method::GET;
        let broken = |error: agent_framework_transport::TransportError| {
            // A question can be asked again. A file can be in work already, so only one that did not arrive is sent again.
            let is_passing = match error.kind() {
                TransportErrorKind::Connect | TransportErrorKind::Busy => true,
                TransportErrorKind::Interrupted | TransportErrorKind::TimedOut => is_question,
                _ => false,
            };
            Failure {
                error: failed("Azure Content Understanding did not answer.").with_source(error),
                is_passing,
                wait: None,
            }
        };
        let answer = self.transport.send(request).await.map_err(broken)?;
        let (status, headers) = (answer.status, answer.headers);
        let body = answer.body.read(LONGEST_ANSWER).await;
        if status.is_success() {
            return Ok((headers, body.map_err(broken)?));
        }
        let body = body.unwrap_or_default();
        let answer = serde_json::from_slice::<ErrorAnswer>(&body);
        let text = format!(
            "Azure Content Understanding answered with the status {}",
            status.as_u16()
        );
        let is_busy = [
            StatusCode::REQUEST_TIMEOUT,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::SERVICE_UNAVAILABLE,
        ];
        Err(Failure {
            error: refused(
                &text,
                Some(status),
                answer.ok().and_then(|answer| answer.error),
            ),
            is_passing: is_busy.contains(&status) || (is_question && status.is_server_error()),
            wait: retry_after(&headers),
        })
    }
}

fn read<T: DeserializeOwned>(body: &[u8]) -> Result<T> {
    // The error of the parser can repeat a value of the file, so it is not a source.
    serde_json::from_slice(body)
        .map_err(|_| failed("The answer of Azure Content Understanding has another form."))
}

/// The id in `https://…/analyzerResults/{id}?api-version=…`. The rest of the address is not used: the credential goes only to the own
/// endpoint.
fn operation_of(place: &str) -> Option<Operation> {
    let (_, rest) = place.rsplit_once("/analyzerResults/")?;
    let id = rest.split(['?', '/', '#']).next()?;
    (!id.is_empty()).then(|| Operation::new(id))
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds = headers
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(Duration::from_secs(seconds))
}

fn step(wait: Option<Duration>) -> Duration {
    wait.unwrap_or(STEP).clamp(SHORTEST_STEP, LONGEST_STEP)
}

pub(crate) fn failed(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::Integration, text)
}

/// The message of the service says what is wrong with the file, so the caller gets it.
fn refused(text: &str, status: Option<StatusCode>, error: Option<ServiceError>) -> Error {
    let (code, message) = error.map_or((None, None), |error| (error.code, error.message));
    let is_letter = |letter: char| letter.is_ascii_alphanumeric() || "_-.".contains(letter);
    let code = code.map(|code| {
        code.chars()
            .filter(|letter| is_letter(*letter))
            .take(100)
            .collect::<String>()
    });
    let code = code.filter(|code| !code.is_empty());
    let message = message.map(|message| one_line(&without_queries(&message), LONGEST_MESSAGE));
    let message = message.filter(|message| !message.is_empty());
    let text = match (&code, message) {
        (None, None) => format!("{text}."),
        (Some(code), None) => format!("{text}: {code}."),
        (None, Some(message)) => format!("{text}: {message}"),
        (Some(code), Some(message)) => format!("{text}: ({code}) {message}"),
    };
    let facts = ServiceFacts::new(status.map(|status| status.as_u16()));
    failed(text)
        .with_detail(facts.with_code(code.as_deref()))
        .with_detail(ServiceFailure { status, code })
}

/// The query of an address can be the key of a file, and the service can repeat the address. So all behind a `?` goes, up to the end of the
/// word.
fn without_queries(message: &str) -> String {
    let is_end = |letter: char| letter.is_whitespace() || letter == '"' || letter == '>';
    let mut out = String::with_capacity(message.len());
    for word in message.split_inclusive(is_end) {
        let start = ["?", "%3F", "%3f"]
            .iter()
            .filter_map(|mark| word.find(mark));
        let Some((address, query)) = start.min().and_then(|start| word.split_at_checked(start))
        else {
            out.push_str(word);
            continue;
        };
        out.push_str(address);
        // A question ends with the same letter.
        let query = query.trim_end_matches(is_end);
        out.push_str(if query == "?" { "?" } else { "?***" });
        out.extend(word.chars().next_back().filter(|letter| is_end(*letter)));
    }
    out
}

/// A text without controls and long spaces, up to this number of letters.
pub(crate) fn one_line(text: &str, longest: usize) -> String {
    let visible: String = text
        .chars()
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect();
    let line = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(longest).collect()
}

impl fmt::Debug for ContentUnderstandingClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContentUnderstandingClient")
            .field("address", &self.transport.server_address())
            .field("api_version", &self.api_version)
            .finish_non_exhaustive()
    }
}

/// The file and its address are private.
impl fmt::Debug for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Url(_) => f.write_str("Url(***)"),
            Self::Bytes { data, media_type } => f
                .debug_struct("Bytes")
                .field("data_bytes", &data.len())
                .field("media_type", media_type)
                .finish(),
        }
    }
}
