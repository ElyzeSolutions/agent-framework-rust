//! The few requests to the service that a store of sessions needs.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{
    ServiceError, Transport, TransportError, TransportErrorKind, TransportRequest, header_text,
};
use http::header::{
    CONTENT_LENGTH, CONTENT_TYPE, ETAG, HeaderName, IF_MATCH, IF_NONE_MATCH, USER_AGENT,
};
use http::{HeaderMap, HeaderValue, Method, StatusCode};

use crate::name::invalid;

const API_VERSION: &str = "2021-12-02";
/// The longest session. One request can carry it.
pub(crate) const LONGEST_SESSION: usize = 100 * 1024 * 1024;
const TIME_LIMIT: Duration = Duration::from_secs(100);
const MOST_TRIES: u32 = 4;
const FIRST_WAIT: Duration = Duration::from_millis(800);
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// The property of a blob with the id of the save that wrote it.
const SAVE_ID: HeaderName = HeaderName::from_static("x-ms-meta-save");

const NO_CONTAINER: &str = "ContainerNotFound";
const NO_BLOB: &str = "BlobNotFound";

/// The version of a blob, as the service names it.
pub(crate) type Tag = HeaderValue;

/// The blobs of one container.
#[derive(Clone)]
pub(crate) struct Blobs {
    transport: Arc<dyn Transport>,
    container: String,
    user_agent: HeaderValue,
}

/// Which blob a write may replace.
pub(crate) enum Replace<'a> {
    /// None: the write makes a new one.
    Nothing,
    /// Only this version.
    Version(&'a Tag),
}

pub(crate) enum Read {
    Found { body: Vec<u8>, tag: Tag },
    NoBlob,
    NoContainer(Error),
}

pub(crate) enum Written {
    Done(Tag),
    /// The blob is not the one that the caller knows.
    Changed,
    NoContainer(Error),
}

/// Who wrote a blob.
pub(crate) struct Head {
    pub(crate) tag: Tag,
    pub(crate) save_id: Option<String>,
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Blobs {
    pub(crate) fn new(
        transport: Arc<dyn Transport>,
        container: String,
        user_agent: HeaderValue,
    ) -> Self {
        Self {
            transport,
            container,
            user_agent,
        }
    }

    /// The place of a blob. It is not a secret: the name has only hashes.
    pub(crate) fn place(&self, blob: &str) -> String {
        let host = self.transport.server_address().unwrap_or_default();
        format!("{host}/{}", self.path(blob))
    }

    fn path(&self, blob: &str) -> String {
        format!("{}/{blob}", self.container)
    }

    pub(crate) async fn read(&self, blob: &str) -> Result<Read> {
        let answer = self
            .send(&Method::GET, self.path(blob), HeaderMap::new(), &[])
            .await?;
        match answer.code() {
            None => Ok(Read::Found {
                tag: answer.tag()?,
                body: answer.body,
            }),
            Some(NO_BLOB) => Ok(Read::NoBlob),
            Some(NO_CONTAINER) => Ok(Read::NoContainer(answer.refusal())),
            Some(_) => Err(answer.refusal()),
        }
    }

    /// Writes a blob in one step: a reader never sees a part of it.
    pub(crate) async fn write(
        &self,
        blob: &str,
        body: &[u8],
        replace: Replace<'_>,
        save_id: &str,
    ) -> Result<Written> {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert("x-ms-blob-type", HeaderValue::from_static("BlockBlob"));
        let save_id = HeaderValue::from_str(save_id);
        let save_id = save_id.map_err(|_| invalid("The id of a save is not a header."))?;
        headers.insert(SAVE_ID, save_id);
        match replace {
            Replace::Nothing => headers.insert(IF_NONE_MATCH, HeaderValue::from_static("*")),
            Replace::Version(tag) => headers.insert(IF_MATCH, tag.clone()),
        };
        let answer = self
            .send(&Method::PUT, self.path(blob), headers, body)
            .await?;
        match answer.code() {
            None => Ok(Written::Done(answer.tag()?)),
            Some("BlobAlreadyExists" | "ConditionNotMet" | NO_BLOB) => Ok(Written::Changed),
            Some(NO_CONTAINER) => Ok(Written::NoContainer(answer.refusal())),
            Some(_) => Err(answer.refusal()),
        }
    }

    /// The version of a blob, and who wrote it. `None`: there is no blob.
    pub(crate) async fn head(&self, blob: &str) -> Result<Option<Head>> {
        let answer = self
            .send(&Method::HEAD, self.path(blob), HeaderMap::new(), &[])
            .await?;
        match answer.code() {
            None => Ok(Some(Head {
                tag: answer.tag()?,
                save_id: header_text(&answer.headers, SAVE_ID.as_str()).map(str::to_owned),
            })),
            Some(NO_BLOB | NO_CONTAINER) => Ok(None),
            Some(_) => Err(answer.refusal()),
        }
    }

    /// Removes this version of a blob with its snapshots. The answer is false when another version is there.
    pub(crate) async fn delete(&self, blob: &str, tag: &Tag) -> Result<bool> {
        let mut headers = HeaderMap::new();
        headers.insert(IF_MATCH, tag.clone());
        let snapshots = HeaderValue::from_static("include");
        headers.insert("x-ms-delete-snapshots", snapshots);
        let answer = self
            .send(&Method::DELETE, self.path(blob), headers, &[])
            .await?;
        match answer.code() {
            // It is not there any more, perhaps because of a first try whose answer got lost.
            None | Some(NO_BLOB | NO_CONTAINER) => Ok(true),
            Some("ConditionNotMet") => Ok(false),
            Some(_) => Err(answer.refusal()),
        }
    }

    /// Makes the container. It is private. It is no error when somebody else was faster.
    pub(crate) async fn create_container(&self) -> Result<()> {
        let path = format!("{}?restype=container", self.container);
        let answer = self.send(&Method::PUT, path, HeaderMap::new(), &[]).await?;
        match answer.code() {
            None | Some("ContainerAlreadyExists") => Ok(()),
            Some(_) => Err(answer.refusal()),
        }
    }

    /// Sends a request, and sends it again when the service is busy or gives no answer. So a write or a delete can happen two times: its condition
    /// refuses the second one.
    async fn send(
        &self,
        method: &Method,
        path: String,
        mut headers: HeaderMap,
        body: &[u8],
    ) -> Result<Answer> {
        headers.insert("x-ms-version", HeaderValue::from_static(API_VERSION));
        headers.insert(USER_AGENT, self.user_agent.clone());
        if *method == Method::PUT {
            headers.insert(CONTENT_LENGTH, body.len().into());
        }
        let mut request = TransportRequest::new(method.clone(), path, body.to_vec());
        request.headers = headers;
        let mut wait = FIRST_WAIT;
        for _ in 1..MOST_TRIES {
            let answer = self.once(request.clone()).await;
            let wanted = match &answer {
                Ok(answer) if answer.is_busy() => answer.wait(),
                Err(error) if can_pass(error) => None,
                _ => return answer.map_err(no_answer),
            };
            let wanted = wanted.unwrap_or(wait);
            if wanted > LONGEST_WAIT {
                return answer.map_err(no_answer);
            }
            tokio::time::sleep(wanted).await;
            wait = wait.saturating_mul(2);
        }
        self.once(request).await.map_err(no_answer)
    }

    async fn once(&self, request: TransportRequest) -> Result<Answer, TransportError> {
        let answer = async {
            let answer = self.transport.send(request).await?;
            Ok(Answer {
                status: answer.status,
                headers: answer.headers,
                body: answer.body.read(LONGEST_SESSION).await?.to_vec(),
            })
        };
        let answer = tokio::time::timeout(TIME_LIMIT, answer).await;
        answer.unwrap_or_else(|_| {
            let text = "the service did not answer in time";
            Err(TransportError::new(TransportErrorKind::TimedOut, text))
        })
    }
}

impl Answer {
    /// Why the service refused the request. `None`: it did the work. A refusal without a reason has an empty one, so nobody takes the
    /// answer of a gateway for "there is no session".
    fn code(&self) -> Option<&str> {
        let is_done = self.status.is_success();
        (!is_done).then(|| header_text(&self.headers, "x-ms-error-code").unwrap_or_default())
    }

    fn tag(&self) -> Result<Tag> {
        let tag = self.headers.get(ETAG).cloned();
        tag.ok_or_else(|| {
            let text = "The answer of Azure Blob Storage has no ETag, so nobody knows the version.";
            Error::new(ErrorKind::Storage, text)
        })
    }

    fn is_busy(&self) -> bool {
        matches!(self.status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504)
    }

    fn service_error(&self) -> ServiceError {
        let code = self.code().map(str::to_owned);
        // The body has nothing that the code does not say, and it can repeat a part of the request.
        ServiceError::new(self.status, self.headers.clone(), Vec::new()).with_code(code)
    }

    fn wait(&self) -> Option<Duration> {
        self.service_error().retry_after()
    }

    fn refusal(&self) -> Error {
        let text = "Azure Blob Storage refused a request.";
        Error::new(ErrorKind::Storage, text).with_source(self.service_error())
    }
}

fn can_pass(error: &TransportError) -> bool {
    matches!(
        error.kind(),
        TransportErrorKind::Connect
            | TransportErrorKind::Busy
            | TransportErrorKind::Interrupted
            | TransportErrorKind::TimedOut
    )
}

fn no_answer(error: TransportError) -> Error {
    let text = "Azure Blob Storage gave no answer.";
    Error::new(ErrorKind::Storage, text).with_source(error)
}
