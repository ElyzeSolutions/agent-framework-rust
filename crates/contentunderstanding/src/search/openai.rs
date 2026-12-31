//! The files and the vector stores of `OpenAI`, which Microsoft Foundry has too.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{Transport, TransportRequest};
use http::header::CONTENT_TYPE;
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use percent_encoding::utf8_percent_encode;
use serde::Deserialize;
use serde_json::json;
use tokio::time::sleep;
use uuid::Uuid;

use super::FileSearchBackend;
use crate::client::{PATH, failed};

const LONGEST_ANSWER: usize = 1024 * 1024;
/// The time between two questions, when the service names no time.
const STEP: Duration = Duration::from_secs(1);
const LONGEST_STEP: Duration = Duration::from_secs(30);

/// Puts files into a vector store of `OpenAI` or of Microsoft Foundry.
#[derive(Clone)]
pub struct OpenAiFiles {
    transport: Arc<dyn Transport>,
    purpose: &'static str,
}

#[derive(Deserialize)]
struct File {
    id: String,
}

#[derive(Deserialize)]
struct FileInStore {
    #[serde(default)]
    status: String,
    last_error: Option<LastError>,
}

#[derive(Deserialize)]
struct LastError {
    code: Option<String>,
}

impl OpenAiFiles {
    /// Uploads to `OpenAI`. The address of the transport ends with `/v1`, and it adds the credential.
    pub fn openai(transport: impl Transport + 'static) -> Self {
        Self {
            transport: Arc::new(transport),
            purpose: "user_data",
        }
    }

    /// Uploads to Microsoft Foundry.
    pub fn foundry(transport: impl Transport + 'static) -> Self {
        Self {
            transport: Arc::new(transport),
            purpose: "assistants",
        }
    }

    async fn upload(&self, filename: &str, content: &[u8]) -> Result<String> {
        let boundary = Uuid::new_v4().simple().to_string();
        let mut request = TransportRequest::new(
            Method::POST,
            "files",
            form(&boundary, self.purpose, filename, content),
        );
        let media_type = format!("multipart/form-data; boundary={boundary}");
        let media_type = HeaderValue::from_str(&media_type).map_err(Error::other)?;
        request.headers.insert(CONTENT_TYPE, media_type);
        let (_, body) = self.send(request).await?;
        let file: File = read(&body)?;
        Ok(file.id)
    }

    async fn add_to_store(&self, vector_store_id: &str, file_id: &str) -> Result<()> {
        let path = format!("vector_stores/{}/files", in_path(vector_store_id)?);
        let body = json!({"file_id": file_id}).to_string();
        let mut request = store_request(Method::POST, path, body);
        let json = HeaderValue::from_static("application/json");
        request.headers.insert(CONTENT_TYPE, json);
        self.send(request).await.map(drop)
    }

    async fn send(&self, request: TransportRequest) -> Result<(HeaderMap, Vec<u8>)> {
        let answer = self.transport.send(request).await.map_err(no_answer)?;
        let (status, headers) = (answer.status, answer.headers);
        if !status.is_success() {
            let text = format!(
                "The store for files answered with the status {}.",
                status.as_u16()
            );
            return Err(failed(text).with_detail::<StatusCode>(status));
        }
        let body = answer.body.read(LONGEST_ANSWER).await.map_err(no_answer)?;
        Ok((headers, body.to_vec()))
    }
}

impl FileSearchBackend for OpenAiFiles {
    fn upload_file<'a>(
        &'a self,
        vector_store_id: &'a str,
        filename: &'a str,
        content: &'a [u8],
    ) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let file_id = self.upload(filename, content).await?;
            if let Err(error) = self.add_to_store(vector_store_id, &file_id).await {
                // Nobody could find the file again.
                if self.delete_file(&file_id).await.is_err() {
                    tracing::warn!(file_id, "a file without a store was not deleted");
                }
                return Err(error);
            }
            Ok(file_id)
        })
    }

    fn wait_until_indexed<'a>(
        &'a self,
        vector_store_id: &'a str,
        file_id: &'a str,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let (store, file) = (in_path(vector_store_id)?, in_path(file_id)?);
            let path = format!("vector_stores/{store}/files/{file}");
            loop {
                let request = store_request(Method::GET, path.clone(), String::new());
                let (headers, body) = self.send(request).await?;
                let file: FileInStore = read(&body)?;
                match file.status.as_str() {
                    "completed" => return Ok(()),
                    "in_progress" => sleep(step(&headers)).await,
                    _ => {
                        let code = file.last_error.and_then(|error| error.code);
                        let code = code.unwrap_or_else(|| "no reason".to_owned());
                        let text = format!("The store did not index the file: {code}.");
                        return Err(failed(text));
                    }
                }
            }
        })
    }

    fn delete_file<'a>(&'a self, file_id: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let path = format!("files/{}", in_path(file_id)?);
            let request = TransportRequest::new(Method::DELETE, path, String::new());
            match self.send(request).await {
                Err(error) if error.detail() == Some(&StatusCode::NOT_FOUND) => Ok(()),
                answer => answer.map(drop),
            }
        })
    }
}

/// An id in an address. A name of dots alone would lead to another address.
fn in_path(id: &str) -> Result<String> {
    if id.trim_matches('.').is_empty() {
        let text = "The id of a file or of a store is not possible.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Ok(utf8_percent_encode(id, PATH).to_string())
}

fn store_request(method: Method, path: String, body: String) -> TransportRequest {
    let mut request = TransportRequest::new(method, path, body);
    let version = HeaderValue::from_static("assistants=v2");
    let name = HeaderName::from_static("openai-beta");
    request.headers.insert(name, version);
    request
}

fn step(headers: &HeaderMap) -> Duration {
    let wait = headers.get("openai-poll-after-ms");
    let wait = wait.and_then(|wait| wait.to_str().ok()?.parse().ok());
    let wait = wait.map_or(STEP, Duration::from_millis);
    wait.clamp(STEP / 10, LONGEST_STEP)
}

fn read<'a, T: Deserialize<'a>>(body: &'a [u8]) -> Result<T> {
    serde_json::from_slice(body).map_err(|error| {
        failed("The answer of the store for files has another form.").with_source(error)
    })
}

fn no_answer(error: agent_framework_transport::TransportError) -> Error {
    failed("The store for files did not answer.").with_source(error)
}

/// The two parts of the upload. A browser writes a quote in a name in the same way.
fn form(boundary: &str, purpose: &str, filename: &str, content: &[u8]) -> Vec<u8> {
    let filename = filename.replace('"', "%22");
    let filename = filename.replace('\r', "%0D").replace('\n', "%0A");
    let start = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"purpose\"\r\n\r\n{purpose}\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n"
    );
    let end = format!("\r\n--{boundary}--\r\n");
    [start.as_bytes(), content, end.as_bytes()].concat()
}

impl fmt::Debug for OpenAiFiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiFiles")
            .field("address", &self.transport.server_address())
            .field("purpose", &self.purpose)
            .finish_non_exhaustive()
    }
}
