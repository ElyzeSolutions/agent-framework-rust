//! Clients of images, speech, files and vector stores without a service, and the forms that they send.

use agent_framework_core::types::Result;
use agent_framework_openai::client::{ClientBuilder, Environment};
use agent_framework_openai::media::{
    OpenAiFileClient, OpenAiImageGenerator, OpenAiRealtimeClient, OpenAiSpeechToTextClient,
    OpenAiTextToSpeechClient, OpenAiVectorStoreClient,
};
use agent_framework_testkit::FakeTransport;
use agent_framework_transport::TransportRequest;
use futures_util::{Stream, TryStreamExt as _};
use http::header::CONTENT_TYPE;

/// A builder that sees no variable of this machine and sends to this service.
fn of<Own>(builder: ClientBuilder<Own>, service: &FakeTransport) -> ClientBuilder<Own> {
    builder
        .environment(Environment::empty())
        .transport(service.clone())
}

pub fn images(service: &FakeTransport) -> OpenAiImageGenerator {
    let builder = of(OpenAiImageGenerator::builder(), service);
    builder.model("gpt-image-1").build().unwrap()
}

pub fn listener(service: &FakeTransport, model: &str) -> OpenAiSpeechToTextClient {
    let builder = of(OpenAiSpeechToTextClient::builder(), service);
    builder.model(model).build().unwrap()
}

pub fn speaker(service: &FakeTransport, model: &str) -> OpenAiTextToSpeechClient {
    let builder = of(OpenAiTextToSpeechClient::builder(), service);
    builder.model(model).build().unwrap()
}

pub fn files(service: &FakeTransport) -> OpenAiFileClient {
    of(OpenAiFileClient::builder(), service).build().unwrap()
}

pub fn stores(service: &FakeTransport) -> OpenAiVectorStoreClient {
    let builder = of(OpenAiVectorStoreClient::builder(), service);
    builder.build().unwrap()
}

/// A client whose service answers with this live session.
pub fn live(service: &FakeTransport) -> OpenAiRealtimeClient {
    let builder = of(OpenAiRealtimeClient::builder(), service);
    let builder = builder.model("gpt-realtime");
    builder.build().unwrap()
}

/// All items of a list.
pub async fn all<T>(list: impl Stream<Item = Result<T>>) -> Result<Vec<T>> {
    list.try_collect().await
}

/// One part of a form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub file_name: Option<String>,
    pub media_type: Option<String>,
    pub bytes: Vec<u8>,
}

impl Part {
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.bytes).unwrap()
    }
}

/// Reads a form as a server does.
pub fn form(request: &TransportRequest) -> Vec<Part> {
    let kind = request.headers[CONTENT_TYPE].to_str().unwrap();
    let boundary = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
    let (start, between, end) = (
        format!("--{boundary}\r\n"),
        format!("\r\n--{boundary}\r\n"),
        format!("\r\n--{boundary}--\r\n"),
    );
    let body = request.body.strip_prefix(start.as_bytes()).unwrap();
    let body = body.strip_suffix(end.as_bytes()).unwrap();
    split(body, between.as_bytes()).map(part).collect()
}

/// The fields of a form that are no files.
pub fn fields(request: &TransportRequest) -> Vec<(String, String)> {
    let parts = form(request).into_iter();
    let texts = parts.filter(|part| part.file_name.is_none());
    let mut fields: Vec<_> = texts
        .map(|part| (part.name.clone(), part.text().to_owned()))
        .collect();
    fields.sort();
    fields
}

/// The files of a form.
pub fn sent_files(request: &TransportRequest) -> Vec<Part> {
    let parts = form(request).into_iter();
    parts.filter(|part| part.file_name.is_some()).collect()
}

fn split<'a>(mut body: &'a [u8], mark: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
    let mut parts = Vec::new();
    while let Some(at) = body.windows(mark.len()).position(|it| it == mark) {
        parts.push(&body[..at]);
        body = &body[at + mark.len()..];
    }
    parts.push(body);
    parts.into_iter()
}

fn part(part: &[u8]) -> Part {
    let at = part.windows(4).position(|it| it == b"\r\n\r\n").unwrap();
    let head = std::str::from_utf8(&part[..at]).unwrap();
    let value = |mark: &str| {
        let (_, rest) = head.split_once(mark)?;
        Some(rest.split_once('"').unwrap().0.to_owned())
    };
    let media_type = head.split_once("Content-Type: ").map(|(_, rest)| rest);
    Part {
        name: value("; name=\"").unwrap(),
        file_name: value("; filename=\""),
        media_type: media_type.map(|kind| kind.lines().next().unwrap().to_owned()),
        bytes: part[at + 4..].to_vec(),
    }
}
