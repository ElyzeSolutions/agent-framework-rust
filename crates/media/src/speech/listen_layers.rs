//! The layers around a client that writes down speech.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::StreamWatch;
use agent_framework_core::types::Result;
use tracing::{debug, warn};

use super::{
    SpeechToTextClient, SpeechToTextOptions, SpeechToTextRequest, SpeechToTextResponse,
    SpeechToTextStream, SpeechToTextUpdate,
};
use crate::private::trace_private;
use crate::{Layers, ServiceInfo};

type Next = Arc<dyn SpeechToTextClient>;

impl Layers<dyn SpeechToTextClient> {
    /// Starts with the client that does the work.
    pub fn new(client: impl SpeechToTextClient + 'static) -> Self {
        Self::around(Arc::new(client))
    }

    /// Changes the options of each request. The request of the caller stays as it is when the caller keeps a copy.
    pub fn configure(
        self,
        change: impl Fn(&mut SpeechToTextOptions) + Send + Sync + 'static,
    ) -> Self {
        self.wrap_fn(move |mut request, next| {
            change(&mut request.options);
            next.listen(request)
        })
    }

    /// Adds a function around each request. It gets the request and the next client.
    pub fn wrap_fn(
        self,
        call: impl Fn(SpeechToTextRequest, &dyn SpeechToTextClient) -> SpeechToTextStream
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.layer(move |next| Arc::new(WithFunction { next, call }))
    }

    /// Writes each request to the log: `debug` without its content, `trace` with it when the
    /// program also allows private data in its [`Telemetry`](agent_framework_core::telemetry::Telemetry).
    pub fn logged(self) -> Self {
        self.layer(|next| Arc::new(Logged(next)))
    }
}

struct WithFunction<F> {
    next: Next,
    call: F,
}

impl<F> SpeechToTextClient for WithFunction<F>
where
    F: Fn(SpeechToTextRequest, &dyn SpeechToTextClient) -> SpeechToTextStream + Send + Sync,
{
    fn info(&self) -> &ServiceInfo {
        self.next.info()
    }

    fn listen(&self, request: SpeechToTextRequest) -> SpeechToTextStream {
        (self.call)(request, self.next.as_ref())
    }
}

struct Logged(Next);

impl SpeechToTextClient for Logged {
    fn info(&self) -> &ServiceInfo {
        self.0.info()
    }

    fn listen(&self, request: SpeechToTextRequest) -> SpeechToTextStream {
        debug!(
            bytes = request.audio.bytes.len(),
            "The transcription request starts."
        );
        trace_private!(options = ?request.options, "The options of the transcription request.");
        self.0.listen(request).watch(LogWatch)
    }
}

struct LogWatch;

impl StreamWatch<SpeechToTextUpdate, SpeechToTextResponse> for LogWatch {
    fn update(&mut self, update: SpeechToTextUpdate) -> BoxFuture<'_, Result<SpeechToTextUpdate>> {
        trace_private!(kind = %update.kind, text = update.text(), "A part of the transcription.");
        Box::pin(std::future::ready(Ok(update)))
    }

    fn end(
        &mut self,
        end: Result<SpeechToTextResponse>,
    ) -> BoxFuture<'_, Result<SpeechToTextResponse>> {
        match &end {
            Ok(response) => {
                debug!(
                    parts = response.contents.len(),
                    "The transcription is ready."
                );
                trace_private!(text = response.text(), "The text of the transcription.");
            }
            Err(error) => warn!(kind = ?error.kind(), "The transcription request failed."),
        }
        Box::pin(std::future::ready(end))
    }
}
