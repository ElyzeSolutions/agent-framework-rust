//! Clients that answer from a function, and what several files of tests share.

use std::fmt::Debug;
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::{Enable, Telemetry};
use agent_framework_core::types::{Content, JsonMap, Result};
use agent_framework_media::files::{FileClient, FileDownload, FileInfo, FileList, FileOptions};
use agent_framework_media::image::{ImageGenerator, ImageRequest, ImageResponse};
use agent_framework_media::realtime::{
    ClientMessage, RealtimeClient, RealtimeOptions, RealtimeRequest, RealtimeSession,
    RealtimeStream, ServerMessage,
};
use agent_framework_media::speech::{
    SpeechToTextClient, SpeechToTextRequest, SpeechToTextStream, TextToSpeechClient,
    TextToSpeechRequest, TextToSpeechStream,
};
use agent_framework_media::{FileData, ServiceInfo};
use agent_framework_testkit::Logs;
use futures_util::StreamExt;
use futures_util::stream;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use tracing::Level;

/// Reads the log of a program that allows private data in it, as .NET with the level `Trace`.
pub fn private_logs() -> Logs {
    Telemetry::process().enable(Enable::sensitive());
    Logs::start()
}

/// Runs a function for each request.
#[derive(Clone)]
pub struct Fake<F>(pub ServiceInfo, pub F);

pub fn fake<F>(answer: F) -> Fake<F> {
    Fake(ServiceInfo::default(), answer)
}

impl<F: Fn(ImageRequest) -> Result<ImageResponse> + Send + Sync> ImageGenerator for Fake<F> {
    fn info(&self) -> &ServiceInfo {
        &self.0
    }

    fn generate(&self, request: ImageRequest) -> BoxFuture<'_, Result<ImageResponse>> {
        Box::pin(async move { (self.1)(request) })
    }
}

impl<F: Fn(SpeechToTextRequest) -> SpeechToTextStream + Send + Sync> SpeechToTextClient
    for Fake<F>
{
    fn info(&self) -> &ServiceInfo {
        &self.0
    }

    fn listen(&self, request: SpeechToTextRequest) -> SpeechToTextStream {
        (self.1)(request)
    }
}

impl<F: Fn(TextToSpeechRequest) -> TextToSpeechStream + Send + Sync> TextToSpeechClient
    for Fake<F>
{
    fn info(&self) -> &ServiceInfo {
        &self.0
    }

    fn speak(&self, request: TextToSpeechRequest) -> TextToSpeechStream {
        (self.1)(request)
    }
}

/// What a client for files got.
#[derive(Debug, Clone, Default)]
pub struct FileCall {
    pub work: &'static str,
    pub id: String,
    pub file: FileData,
    pub options: FileOptions,
}

/// A client for files that gives the same answer to each request.
#[derive(Clone, Default)]
pub struct FakeFiles {
    pub info: ServiceInfo,
    /// The answer to a download.
    pub file: FileData,
    pub calls: Arc<Mutex<Vec<FileCall>>>,
    /// Each request fails.
    pub error: Option<agent_framework_core::types::Error>,
}

impl FakeFiles {
    pub fn with_file(file: FileData) -> Self {
        Self {
            file,
            ..Self::default()
        }
    }

    pub fn call(&self) -> FileCall {
        let mut calls = self.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        calls.remove(0)
    }

    fn answer<T>(
        &self,
        work: &'static str,
        id: &str,
        file: FileData,
        options: FileOptions,
        answer: T,
    ) -> Result<T> {
        self.calls.lock().unwrap().push(FileCall {
            work,
            id: id.to_owned(),
            file,
            options,
        });
        self.error.clone().map_or(Ok(answer), Err)
    }
}

impl FileClient for FakeFiles {
    fn info(&self) -> &ServiceInfo {
        &self.info
    }

    fn upload(&self, file: FileData, options: FileOptions) -> BoxFuture<'_, Result<FileInfo>> {
        let answer = FileInfo::new("file-1");
        let answer = self.answer("upload", "", file, options, answer);
        Box::pin(std::future::ready(answer))
    }

    fn download<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<FileDownload>> {
        let answer = FileDownload::from_data(self.file.clone());
        let answer = self.answer("download", id, FileData::default(), options, answer);
        Box::pin(std::future::ready(answer))
    }

    fn find<'a>(
        &'a self,
        id: &'a str,
        options: FileOptions,
    ) -> BoxFuture<'a, Result<Option<FileInfo>>> {
        let answer = Some(FileInfo::new(id));
        let answer = self.answer("find", id, FileData::default(), options, answer);
        Box::pin(std::future::ready(answer))
    }

    fn list(&self, options: FileOptions) -> FileList {
        let first = Ok(FileInfo::new("file-1"));
        let second = FileInfo::new("file-2");
        let second = self.answer("list", "", FileData::default(), options, second);
        stream::iter([first, second]).boxed()
    }

    fn delete<'a>(&'a self, id: &'a str, options: FileOptions) -> BoxFuture<'a, Result<bool>> {
        let answer = self.answer("delete", id, FileData::default(), options, true);
        Box::pin(std::future::ready(answer))
    }
}

/// Keeps what a client got.
pub type Seen<T> = Arc<Mutex<Vec<T>>>;

pub fn seen<T>() -> Seen<T> {
    Arc::new(Mutex::new(Vec::new()))
}

/// The value is the same after JSON and back.
pub fn round_trips<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: &T) {
    let text = serde_json::to_string(value).unwrap();
    assert_eq!(&serde_json::from_str::<T>(&text).unwrap(), value, "{text}");
}

pub fn map(value: serde_json::Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

/// Open values that several tests use.
pub fn extra() -> JsonMap {
    map(json!({"key": "value", "number": 42}))
}

pub fn usage(counts: &[(&'static str, i64)]) -> agent_framework_core::types::UsageDetails {
    let start = agent_framework_core::types::UsageDetails::new();
    counts
        .iter()
        .fold(start, |all, (name, count)| all.with(*name, *count))
}

pub fn sound(byte: u8) -> Content {
    Content::data([byte], "audio/mpeg")
}

/// The lines of one level, and the lines that everybody can read who does not ask for the content.
pub fn split(lines: Vec<(Level, String)>) -> (Vec<String>, Vec<String>) {
    let (with_content, without) = lines
        .into_iter()
        .partition::<Vec<_>, _>(|(level, _)| *level == Level::TRACE);
    let texts = |lines: Vec<(_, String)>| lines.into_iter().map(|(_, text)| text).collect();
    (texts(with_content), texts(without))
}

/// A live session that says the same to each reader.
#[derive(Clone, Default)]
pub struct FakeSession {
    messages: Vec<ServerMessage>,
    error: Option<agent_framework_core::types::Error>,
}

impl FakeSession {
    pub fn saying<const N: usize>(messages: [ServerMessage; N]) -> Self {
        Self {
            messages: messages.into(),
            error: None,
        }
    }

    pub fn failing(error: agent_framework_core::types::Error) -> Self {
        Self {
            messages: Vec::new(),
            error: Some(error),
        }
    }
}

impl RealtimeSession for FakeSession {
    fn options(&self) -> Option<Arc<RealtimeOptions>> {
        None
    }

    fn send(&self, _: ClientMessage) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::ready(self.error.clone().map_or(Ok(()), Err)))
    }

    fn receive(&self) -> RealtimeStream {
        let Self { messages, error } = self.clone();
        RealtimeStream::generate(|out| async move {
            for message in messages {
                out.send(message).await;
            }
            error.map_or(Ok(()), Err)
        })
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

/// Opens the same session each time.
pub struct FakeRealtime(ServiceInfo, FakeSession);

impl FakeRealtime {
    pub fn new(session: FakeSession) -> Self {
        Self(ServiceInfo::default(), session)
    }
}

impl RealtimeClient for FakeRealtime {
    fn info(&self) -> &ServiceInfo {
        &self.0
    }

    fn open(&self, _: RealtimeRequest) -> BoxFuture<'_, Result<Arc<dyn RealtimeSession>>> {
        let session: Arc<dyn RealtimeSession> = Arc::new(self.1.clone());
        Box::pin(std::future::ready(Ok(session)))
    }
}
