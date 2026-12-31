//! Foundry Local without Foundry Local, and answers of its web service.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{ChatResponse, Error, ErrorKind, Message, Result};
use agent_framework_core::{
    BoxFuture, ChatClient as _, ChatOptions, ChatRequest, Delivery, Environment,
};
use agent_framework_foundry_local::{
    Catalog, Device, Download, FoundryLocalClient, FoundryLocalClientBuilder, LocalModel,
    LocalService,
};
use agent_framework_testkit::{FakeTransport, HttpReply};
use http::StatusCode;
use serde_json::{Value, json};
use tokio::sync::Notify;

pub const MODEL: &str = "test-model-id";
pub const URL: &str = "http://localhost:5272";
/// Both ways to read an answer.
pub const BOTH: [bool; 2] = [false, true];

/// A model. Copies are the same model.
#[derive(Clone)]
pub struct FakeModel(Arc<ModelState>);

struct ModelState {
    id: String,
    device: Option<Device>,
    /// Other variants under the same short name.
    more: Mutex<Vec<FakeModel>>,
    is_loaded: AtomicBool,
    downloads: Mutex<Vec<Download>>,
    loads: AtomicUsize,
    /// `download` or `load`.
    fails_at: Mutex<Option<&'static str>>,
    gate: Mutex<Option<Arc<Gate>>>,
}

/// Holds the loading of a model until the test opens it.
#[derive(Default)]
pub struct Gate {
    pub entered: Notify,
    pub open: Notify,
}

impl FakeModel {
    pub fn new(id: &str, device: Option<Device>) -> Self {
        Self(Arc::new(ModelState {
            id: id.to_owned(),
            device,
            more: Mutex::default(),
            is_loaded: AtomicBool::new(false),
            downloads: Mutex::default(),
            loads: AtomicUsize::new(0),
            fails_at: Mutex::default(),
            gate: Mutex::default(),
        }))
    }

    pub fn with_variant(self, variant: &Self) -> Self {
        self.0.more.lock().unwrap().push(variant.clone());
        self
    }

    pub fn fail_at(&self, stage: Option<&'static str>) {
        *self.0.fails_at.lock().unwrap() = stage;
    }

    /// The next loading waits.
    pub fn hold(&self) -> Arc<Gate> {
        let gate = Arc::new(Gate::default());
        *self.0.gate.lock().unwrap() = Some(Arc::clone(&gate));
        gate
    }

    pub fn set_loaded(&self) {
        self.0.is_loaded.store(true, Ordering::SeqCst);
    }

    /// How often the model was downloaded and loaded.
    pub fn counts(&self) -> (usize, usize) {
        let loads = self.0.loads.load(Ordering::SeqCst);
        (self.0.downloads.lock().unwrap().len(), loads)
    }

    /// The settings of the only download.
    pub fn download_settings(&self) -> Download {
        let downloads = self.0.downloads.lock().unwrap();
        let [download] = downloads.as_slice() else {
            panic!("one download")
        };
        download.clone()
    }

    fn fails(&self, stage: &str) -> bool {
        *self.0.fails_at.lock().unwrap() == Some(stage)
    }
}

pub fn failure(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::ChatClient, text)
}

impl LocalModel for FakeModel {
    fn id(&self) -> &str {
        &self.0.id
    }

    fn device(&self) -> Option<Device> {
        self.0.device
    }

    fn variants(&self) -> Vec<Arc<dyn LocalModel>> {
        let more = self.0.more.lock().unwrap().clone();
        let all = std::iter::once(self.clone()).chain(more);
        all.map(|model| Arc::new(model) as Arc<dyn LocalModel>)
            .collect()
    }

    fn is_loaded(&self) -> BoxFuture<'_, Result<bool>> {
        Box::pin(async { Ok(self.0.is_loaded.load(Ordering::SeqCst)) })
    }

    fn download(&self, settings: Download) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.0.downloads.lock().unwrap().push(settings.clone());
            let cancel = settings.cancel.as_ref();
            if cancel.is_some_and(|cancel| cancel.load(Ordering::SeqCst)) {
                return Err(failure("download cancelled"));
            }
            if self.fails("download") {
                return Err(failure("download failed"));
            }
            if let Some(progress) = settings.progress {
                progress(100.0);
            }
            Ok(())
        })
    }

    fn load(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async {
            self.0.loads.fetch_add(1, Ordering::SeqCst);
            if self.fails("load") {
                return Err(failure("load failed"));
            }
            let gate = self.0.gate.lock().unwrap().take();
            if let Some(gate) = gate {
                gate.entered.notify_one();
                gate.open.notified().await;
            }
            self.set_loaded();
            Ok(())
        })
    }
}

/// The manager of a process. Each name finds its model, as long as the catalog has one.
pub struct FakeService {
    pub public: FakeModel,
    pub local: FakeModel,
    urls: Mutex<Vec<String>>,
    /// The address after a start. `None`: the start fails.
    gives: Mutex<Option<Vec<String>>>,
    log: Mutex<Vec<String>>,
    /// `lookup`: no catalog has a model. `catalog`: no catalog can be read.
    pub fails_at: Mutex<Option<&'static str>>,
}

impl FakeService {
    /// A service that runs.
    pub fn running() -> Arc<Self> {
        Self::with(
            FakeModel::new(MODEL, Some(Device::Cpu)),
            &[URL],
            Some(&[URL]),
        )
    }

    /// A service that must be started, with the address that it has then.
    pub fn stopped(gives: Option<&[&str]>) -> Arc<Self> {
        Self::with(FakeModel::new(MODEL, Some(Device::Cpu)), &[], gives)
    }

    pub fn of(public: FakeModel) -> Arc<Self> {
        Self::with(public, &[URL], Some(&[URL]))
    }

    fn with(public: FakeModel, urls: &[&str], gives: Option<&[&str]>) -> Arc<Self> {
        let owned = |urls: &[&str]| urls.iter().map(|url| (*url).to_owned()).collect();
        Arc::new(Self {
            public,
            local: FakeModel::new("local-model:1", Some(Device::Cpu)),
            urls: Mutex::new(owned(urls)),
            gives: Mutex::new(gives.map(owned)),
            log: Mutex::default(),
            fails_at: Mutex::default(),
        })
    }

    pub fn of_catalog(&self, catalog: Catalog) -> &FakeModel {
        match catalog {
            Catalog::Public => &self.public,
            Catalog::Local => &self.local,
            other => panic!("{other:?} is new"),
        }
    }

    /// What the client did, for example `start`, `stop` or `Public model phi`.
    pub fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    pub fn did(&self, what: &str) -> usize {
        self.log().iter().filter(|line| *line == what).count()
    }

    fn note(&self, line: impl Into<String>) {
        self.log.lock().unwrap().push(line.into());
    }

    fn find(
        &self,
        catalog: Catalog,
        name: &str,
        kind: &str,
    ) -> Result<Option<Arc<dyn LocalModel>>> {
        self.note(format!("{catalog:?} {kind} {name}"));
        match *self.fails_at.lock().unwrap() {
            Some("lookup") => Ok(None),
            Some("catalog") => Err(failure("catalog unavailable")),
            _ => Ok(Some(Arc::new(self.of_catalog(catalog).clone()))),
        }
    }
}

impl LocalService for FakeService {
    fn urls(&self) -> Result<Vec<String>> {
        Ok(self.urls.lock().unwrap().clone())
    }

    fn start(&self) -> BoxFuture<'_, Result<()>> {
        self.note("start");
        let urls = self.gives.lock().unwrap().clone();
        let result = urls.ok_or_else(|| failure("service unavailable"));
        Box::pin(async { result.map(|urls| *self.urls.lock().unwrap() = urls) })
    }

    fn stop(&self) -> BoxFuture<'_, Result<()>> {
        self.note("stop");
        self.urls.lock().unwrap().clear();
        Box::pin(async { Ok(()) })
    }

    fn model<'a>(
        &'a self,
        catalog: Catalog,
        alias: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn LocalModel>>>> {
        Box::pin(async move { self.find(catalog, alias, "model") })
    }

    fn variant<'a>(
        &'a self,
        catalog: Catalog,
        id: &'a str,
    ) -> BoxFuture<'a, Result<Option<Arc<dyn LocalModel>>>> {
        Box::pin(async move { self.find(catalog, id, "variant") })
    }
}

/// A builder for the model `test-model-id` that sees no variable of this machine.
pub fn builder() -> FoundryLocalClientBuilder {
    let builder = FoundryLocalClient::builder().environment(Environment::empty());
    builder.model(MODEL)
}

/// A builder with this service.
pub fn of(service: &Arc<FakeService>) -> FoundryLocalClientBuilder {
    let service: Arc<dyn LocalService> = Arc::<FakeService>::clone(service);
    builder().service(service)
}

/// Makes a client that sends to this server. The model is loaded with the first request.
pub async fn lazy(service: &Arc<FakeService>, server: &FakeTransport) -> FoundryLocalClient {
    let server = server.clone();
    let builder = of(service)
        .prepare_on_request()
        .connect_with(|_| Ok(server));
    builder.build().await.unwrap()
}

/// Runs a future to its end.
pub fn run<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let limited = async { tokio::time::timeout(Duration::from_secs(30), future).await };
    runtime.unwrap().block_on(limited).expect("the test hangs")
}

pub fn build(builder: FoundryLocalClientBuilder) -> Result<FoundryLocalClient> {
    run(builder.build())
}

/// The text of the error of a client that cannot be made.
pub fn refused(builder: FoundryLocalClientBuilder) -> String {
    build(builder).unwrap_err().message().to_owned()
}

pub async fn send(
    client: &FoundryLocalClient,
    options: ChatOptions,
    is_streamed: bool,
) -> Result<ChatResponse> {
    send_all(client, vec![Message::user("Hi")], options, is_streamed).await
}

pub async fn send_all(
    client: &FoundryLocalClient,
    messages: Vec<Message>,
    options: ChatOptions,
    is_streamed: bool,
) -> Result<ChatResponse> {
    let delivery = if is_streamed {
        Delivery::Streamed
    } else {
        Delivery::Whole
    };
    let request = ChatRequest::new(messages, options).with_delivery(delivery);
    client.respond(request).finish().await
}

/// Sends `Hi` with these options to a service that answers `Hello`, and gives the answer and the body of the request.
pub fn exchange(options: &ChatOptions, is_streamed: bool) -> (Result<ChatResponse>, Vec<Value>) {
    let server = FakeTransport::new().otherwise(hello(is_streamed));
    let answer = run(async {
        let client = lazy(&FakeService::running(), &server).await;
        send(&client, options.clone(), is_streamed).await
    });
    (answer, server.bodies())
}

pub fn hello(is_streamed: bool) -> HttpReply {
    text("Hello", is_streamed)
}

pub fn text(text: &str, is_streamed: bool) -> HttpReply {
    completion(json!({"content": text}), is_streamed, "stop")
}

/// The model calls `add` with 2 and 3.
pub fn add_call(is_streamed: bool) -> HttpReply {
    let function = json!({"name": "add", "arguments": "{\"a\":2,\"b\":3}"});
    let call = json!({"index": 0, "id": "call-add", "type": "function", "function": function});
    let message = json!({"content": null, "tool_calls": [call]});
    completion(message, is_streamed, "tool_calls")
}

pub fn completion(mut message: Value, is_streamed: bool, finish_reason: &str) -> HttpReply {
    message["role"] = "assistant".into();
    let usage = json!({"prompt_tokens": 5, "completion_tokens": 3, "total_tokens": 8});
    let mut body = json!({
        "id": "completion-1",
        "created": 0,
        "model": MODEL,
        "object": "chat.completion",
        "choices": [{"index": 0, "message": message, "finish_reason": finish_reason}],
        "usage": usage,
    });
    if !is_streamed {
        return HttpReply::json(&body);
    }
    body["object"] = "chat.completion.chunk".into();
    body["choices"] = json!([{"index": 0, "delta": message, "finish_reason": finish_reason}]);
    let events = format!("data: {body}\n\ndata: [DONE]\n\n");
    HttpReply::status(StatusCode::OK, events).with_header("content-type", "text/event-stream")
}
