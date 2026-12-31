//! What the tests of this crate share.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_contentunderstanding::{
    ContentUnderstandingClient, ContentUnderstandingProvider, DocumentEntry, DocumentStatus,
    FileSearch, FileSearchBackend,
};
use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Message, Result, Role};
use agent_framework_core::{BoxFuture, ContextProvider, Session, Tool, ToolContext, Turn};
use agent_framework_testkit::{FakeTransport, HttpReply, in_time};
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use serde_json::{Value, json};

pub const PDF: &[u8] = b"%PDF-1.4 fake content for testing";
pub const ID: &str = "azure_contentunderstanding";

/// A result of the service, as the Python tests have it.
pub fn result(name: &str) -> Value {
    let path = format!(
        "{}/tests/fixtures/analyze_{name}_result.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The answer to a new file. The result is at `op<number>`.
pub fn accepted(number: usize) -> HttpReply {
    let place =
        format!("https://cu.test/contentunderstanding/analyzerResults/op{number}?api-version=x");
    let name = HeaderName::from_static("operation-location");
    let headers = HeaderMap::from_iter([(name, HeaderValue::from_str(&place).unwrap())]);
    HttpReply::Answer(StatusCode::ACCEPTED, headers, "{}".to_owned())
}

pub fn succeeded(result: &Value) -> HttpReply {
    HttpReply::json(&json!({"id": "op", "status": "Succeeded", "result": result}))
}

/// A service that answers the first file with the first result, and so on.
pub fn service(results: Vec<Value>) -> FakeTransport {
    let started = AtomicUsize::new(0);
    FakeTransport::new().otherwise(HttpReply::decide(move |request| {
        if request.method == Method::POST {
            return accepted(started.fetch_add(1, Ordering::Relaxed));
        }
        let (_, rest) = request.path.split_once("/op").unwrap();
        let number: usize = rest.split('?').next().unwrap().parse().unwrap();
        succeeded(&results[number])
    }))
}

/// A service that gives this answer when somebody asks for a result.
pub fn service_with(answer: HttpReply) -> FakeTransport {
    FakeTransport::new().otherwise(HttpReply::decide(move |request| {
        if request.method == Method::POST {
            accepted(0)
        } else {
            answer.clone()
        }
    }))
}

pub fn pdf_service() -> FakeTransport {
    service(vec![result("pdf"); 4])
}

pub fn provider(service: &FakeTransport) -> ContentUnderstandingProvider {
    ContentUnderstandingProvider::new(ContentUnderstandingClient::new(service.clone()))
}

pub fn file(bytes: &[u8], media_type: &str, name: &str) -> Content {
    Content::data(bytes, media_type).with_property("filename", name)
}

pub fn pdf(name: &str) -> Content {
    file(PDF, "application/pdf", name)
}

/// A message of a person with a text and files.
pub fn message(text: &str, files: impl IntoIterator<Item = Content>) -> Vec<Message> {
    let contents = [Content::text(text)].into_iter().chain(files).collect();
    vec![Message::new(Role::USER, contents)]
}

pub async fn before(
    provider: &ContentUnderstandingProvider,
    session: &Session,
    input: Vec<Message>,
) -> Turn {
    try_before(provider, session, input).await.unwrap()
}

pub async fn try_before(
    provider: &ContentUnderstandingProvider,
    session: &Session,
    input: Vec<Message>,
) -> Result<Turn> {
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.input = input;
    in_time(provider.before_run(&mut turn)).await?;
    Ok(turn)
}

/// The texts that the provider gave to the model.
pub fn notes(turn: &Turn) -> Vec<String> {
    let lists = turn.context().iter();
    let texts = lists.flat_map(|(_, messages)| messages.iter().map(Message::text));
    texts.collect()
}

pub fn has_note(turn: &Turn, part: &str) -> bool {
    notes(turn).iter().any(|note| note.contains(part))
}

pub fn document(
    provider: &ContentUnderstandingProvider,
    session: &Session,
    name: &str,
) -> DocumentEntry {
    provider.documents(session).unwrap().remove(name).unwrap()
}

pub fn status(
    provider: &ContentUnderstandingProvider,
    session: &Session,
    name: &str,
) -> DocumentStatus {
    document(provider, session, name).status
}

/// The number of files that the service got.
pub fn started(service: &FakeTransport) -> usize {
    let sent = service.sent();
    let is_start = |request: &&_| -> bool {
        let request: &agent_framework_transport::TransportRequest = request;
        request.method == Method::POST
    };
    sent.iter().filter(is_start).count()
}

/// Calls the tool that lists the documents.
pub async fn listed(turn: &Turn) -> Value {
    let tool = turn
        .tools
        .iter()
        .find(|tool| tool.name() == "list_documents");
    let answer = tool
        .unwrap()
        .invoke_raw(JsonMap::new(), ToolContext::default());
    serde_json::from_str(answer.await.unwrap().as_str().unwrap()).unwrap()
}

/// A session as a store would give it back.
pub fn session_with(state: &Value) -> Session {
    let mut session = serde_json::to_value(Session::new()).unwrap();
    session["state"] = json!({ID: state});
    serde_json::from_value(session).unwrap()
}

pub fn restored(session: &Session) -> Session {
    serde_json::from_str(&serde_json::to_string(session).unwrap()).unwrap()
}

/// The state of the provider in JSON.
pub fn state(session: &Session) -> Value {
    session.state().unwrap().remove(ID).unwrap_or_default()
}

pub fn entry(status: &str, name: &str) -> Value {
    json!({
        "status": status,
        "filename": name,
        "media_type": "application/pdf",
        "analyzer_id": "prebuilt-documentSearch",
        "analyzed_at": null,
        "analysis_duration_s": null,
        "upload_duration_s": null,
        "result": null,
        "error": null,
    })
}

/// A session with one analysis that a former run started.
pub fn waiting_session(name: &str) -> Session {
    session_with(&json!({
        "documents": {name: entry("analyzing", name)},
        "_pending_tokens": {name: {"continuation_token": "op0", "analyzer_id": "prebuilt-documentSearch"}},
    }))
}

/// What the fake store does with an upload.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Store {
    Works,
    Fails,
    IsSilent,
}

/// A store in memory.
#[derive(Clone, Default)]
pub struct FakeStore(Arc<Mutex<Records>>);

#[derive(Default)]
struct Records {
    answers: Vec<Store>,
    uploads: Vec<(String, String, String)>,
    index_answers: Vec<Store>,
    steps: Vec<String>,
}

impl FakeStore {
    /// These answers of an upload and of the index come first, and then all works.
    pub fn with_answers(self, uploads: &[Store], index: &[Store]) -> Self {
        {
            let mut records = self.0.lock().unwrap();
            records.answers = uploads.to_vec();
            records.index_answers = index.to_vec();
        }
        self
    }

    /// The store, the name and the text of each upload.
    pub fn uploads(&self) -> Vec<(String, String, String)> {
        self.0.lock().unwrap().uploads.clone()
    }

    /// The files that somebody waited for or deleted.
    pub fn steps(&self) -> Vec<String> {
        self.0.lock().unwrap().steps.clone()
    }
}

fn next(answers: &mut Vec<Store>) -> Store {
    if answers.is_empty() {
        Store::Works
    } else {
        answers.remove(0)
    }
}

async fn act(store: Store) -> Result<()> {
    match store {
        Store::Works => Ok(()),
        Store::Fails => Err(Error::new(ErrorKind::Integration, "upload unavailable")),
        Store::IsSilent => std::future::pending().await,
    }
}

impl FileSearchBackend for FakeStore {
    fn upload_file<'a>(
        &'a self,
        vector_store_id: &'a str,
        filename: &'a str,
        content: &'a [u8],
    ) -> BoxFuture<'a, Result<String>> {
        Box::pin(async move {
            let (answer, id) = {
                let mut records = self.0.lock().unwrap();
                let text = String::from_utf8(content.to_vec()).unwrap();
                let upload = (vector_store_id.to_owned(), filename.to_owned(), text);
                records.uploads.push(upload);
                let id = format!("file_{}", records.uploads.len());
                (next(&mut records.answers), id)
            };
            act(answer).await?;
            Ok(id)
        })
    }

    fn wait_until_indexed<'a>(&'a self, _: &'a str, file_id: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let answer = {
                let mut records = self.0.lock().unwrap();
                records.steps.push(format!("index {file_id}"));
                next(&mut records.index_answers)
            };
            act(answer).await
        })
    }

    fn delete_file<'a>(&'a self, file_id: &'a str) -> BoxFuture<'a, Result<()>> {
        let step = format!("delete {file_id}");
        self.0.lock().unwrap().steps.push(step);
        Box::pin(std::future::ready(Ok(())))
    }
}

pub fn search_tool() -> Tool {
    let Value::Object(tool) = json!({"type": "file_search", "vector_store_ids": ["vs_test123"]})
    else {
        unreachable!("it is an object")
    };
    Tool::service(tool)
}

pub fn file_search(store: &FakeStore) -> FileSearch {
    FileSearch::new(store.clone(), "vs_test123", search_tool())
}

pub fn milliseconds(count: u64) -> Duration {
    Duration::from_millis(count)
}
