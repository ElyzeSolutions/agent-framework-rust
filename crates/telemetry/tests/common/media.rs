//! Clients without a service. Each one gives the answers of the test.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, Result, UsageDetails};
use agent_framework_core::{BoxFuture, ModelCallInfo, ResponseStream};
use agent_framework_media::files::{FileClient, FileDownload, FileInfo, FileList, FileOptions};
use agent_framework_media::image::{ImageGenerator, ImageRequest, ImageResponse};
use agent_framework_media::realtime::{
    ClientMessage, RealtimeClient, RealtimeOptions, RealtimeRequest, RealtimeSession,
    RealtimeStream, ServerMessage,
};
use agent_framework_media::speech::{
    SpeechToTextClient, SpeechToTextRequest, SpeechToTextResponse, SpeechToTextStream,
    SpeechToTextUpdate, TextToSpeechClient, TextToSpeechRequest, TextToSpeechResponse,
    TextToSpeechStream, TextToSpeechUpdate,
};
use agent_framework_media::{FileData, ServiceInfo};
use agent_framework_telemetry::ObservedMedia;
use futures_util::{StreamExt as _, stream};

/// A client that gives its answers one after the other. An error is the end.
pub struct Fake<T> {
    info: ServiceInfo,
    answers: Mutex<VecDeque<Result<T>>>,
}

pub fn info() -> ServiceInfo {
    ServiceInfo {
        provider: Some("testservice".to_owned()),
        url: Some("http://localhost:12345/something?key=secret".to_owned()),
        default_model: Some("amazingmodel".to_owned()),
    }
}

impl<T> Fake<T> {
    pub fn new(answers: impl IntoIterator<Item = Result<T>>) -> Arc<Self> {
        Self::at(info(), answers)
    }

    pub fn at(info: ServiceInfo, answers: impl IntoIterator<Item = Result<T>>) -> Arc<Self> {
        Arc::new(Self {
            info,
            answers: Mutex::new(answers.into_iter().collect()),
        })
    }

    fn next(&self) -> Result<T> {
        self.answers.lock().unwrap().pop_front().unwrap()
    }

    fn rest(&self) -> Vec<Result<T>> {
        self.answers.lock().unwrap().drain(..).collect()
    }
}

pub fn broken(text: &str) -> Error {
    Error::new(ErrorKind::ChatClient, text)
}

/// The run of a request with these switches.
pub fn call(telemetry: &Telemetry) -> ModelCallInfo {
    let mut call = ModelCallInfo::default();
    call.values = call.values.with(telemetry.clone());
    call
}

pub fn usage() -> UsageDetails {
    UsageDetails::new()
        .with(UsageDetails::INPUT, 10)
        .with(UsageDetails::OUTPUT, 20)
        .with(UsageDetails::TOTAL, 30)
}

pub fn images(fake: Arc<Fake<ImageResponse>>) -> Arc<dyn ImageGenerator> {
    ObservedMedia::from_shared(fake as Arc<dyn ImageGenerator>)
}

pub fn listener(fake: Arc<Fake<SpeechToTextUpdate>>) -> Arc<dyn SpeechToTextClient> {
    ObservedMedia::from_shared(fake as Arc<dyn SpeechToTextClient>)
}

pub fn speaker(fake: Arc<Fake<TextToSpeechUpdate>>) -> Arc<dyn TextToSpeechClient> {
    ObservedMedia::from_shared(fake as Arc<dyn TextToSpeechClient>)
}

pub fn files(fake: Arc<Fake<FileInfo>>) -> Arc<dyn FileClient> {
    ObservedMedia::from_shared(fake as Arc<dyn FileClient>)
}

/// Live sessions. The first one says all of it.
pub fn live(fake: Arc<Fake<ServerMessage>>) -> Arc<dyn RealtimeClient> {
    ObservedMedia::from_shared(Arc::new(Live(fake)) as Arc<dyn RealtimeClient>)
}

impl ImageGenerator for Fake<ImageResponse> {
    fn info(&self) -> &ServiceInfo {
        &self.info
    }

    fn generate(&self, _request: ImageRequest) -> BoxFuture<'_, Result<ImageResponse>> {
        Box::pin(std::future::ready(self.next()))
    }
}

impl SpeechToTextClient for Fake<SpeechToTextUpdate> {
    fn info(&self) -> &ServiceInfo {
        &self.info
    }

    fn listen(&self, _request: SpeechToTextRequest) -> SpeechToTextStream {
        let parts = self.rest();
        ResponseStream::generate(|out| async move {
            let mut all = Vec::new();
            for part in parts {
                let part = part?;
                all.push(part.clone());
                out.send(part).await;
            }
            SpeechToTextResponse::from_updates(all)
        })
    }
}

impl TextToSpeechClient for Fake<TextToSpeechUpdate> {
    fn info(&self) -> &ServiceInfo {
        &self.info
    }

    fn speak(&self, _request: TextToSpeechRequest) -> TextToSpeechStream {
        let parts = self.rest();
        ResponseStream::generate(|out| async move {
            let mut all = Vec::new();
            for part in parts {
                let part = part?;
                all.push(part.clone());
                out.send(part).await;
            }
            TextToSpeechResponse::from_updates(all)
        })
    }
}

impl FileClient for Fake<FileInfo> {
    fn info(&self) -> &ServiceInfo {
        &self.info
    }

    fn upload(&self, _file: FileData, _options: FileOptions) -> BoxFuture<'_, Result<FileInfo>> {
        Box::pin(std::future::ready(self.next()))
    }

    fn download<'a>(
        &'a self,
        _id: &'a str,
        _options: FileOptions,
    ) -> BoxFuture<'a, Result<FileDownload>> {
        let answer = self.next().map(|info| FileDownload {
            media_type: info.media_type,
            name: info.name,
            body: stream::empty().boxed(),
        });
        Box::pin(std::future::ready(answer))
    }

    fn find<'a>(
        &'a self,
        _id: &'a str,
        _options: FileOptions,
    ) -> BoxFuture<'a, Result<Option<FileInfo>>> {
        Box::pin(std::future::ready(self.next().map(Some)))
    }

    fn list(&self, _options: FileOptions) -> FileList {
        stream::iter(self.rest()).boxed()
    }

    fn delete<'a>(&'a self, _id: &'a str, _options: FileOptions) -> BoxFuture<'a, Result<bool>> {
        Box::pin(std::future::ready(self.next().map(|_| true)))
    }
}

struct Live(Arc<Fake<ServerMessage>>);

impl RealtimeClient for Live {
    fn info(&self) -> &ServiceInfo {
        &self.0.info
    }

    fn open(&self, request: RealtimeRequest) -> BoxFuture<'_, Result<Arc<dyn RealtimeSession>>> {
        let session = Session {
            options: request.options.map(Arc::new),
            service: Arc::clone(&self.0),
        };
        let session: Arc<dyn RealtimeSession> = Arc::new(session);
        Box::pin(std::future::ready(Ok(session)))
    }
}

struct Session {
    options: Option<Arc<RealtimeOptions>>,
    service: Arc<Fake<ServerMessage>>,
}

impl RealtimeSession for Session {
    fn options(&self) -> Option<Arc<RealtimeOptions>> {
        self.options.clone()
    }

    fn send(&self, _message: ClientMessage) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn receive(&self) -> RealtimeStream {
        let says = self.service.rest();
        RealtimeStream::generate(|out| async move {
            for said in says {
                out.send(said?).await;
            }
            Ok(())
        })
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }
}
