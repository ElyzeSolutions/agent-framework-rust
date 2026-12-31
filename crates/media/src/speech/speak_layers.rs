//! The layers around a client that reads a text aloud.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::StreamWatch;
use agent_framework_core::types::Result;
use tracing::{debug, trace, warn};

use super::{
    TextToSpeechClient, TextToSpeechOptions, TextToSpeechRequest, TextToSpeechResponse,
    TextToSpeechStream, TextToSpeechUpdate,
};
use crate::private::trace_private;
use crate::{Layers, ServiceInfo};

type Next = Arc<dyn TextToSpeechClient>;

impl Layers<dyn TextToSpeechClient> {
    /// Starts with the client that does the work.
    pub fn new(client: impl TextToSpeechClient + 'static) -> Self {
        Self::around(Arc::new(client))
    }

    /// Changes the options of each request. The request of the caller stays as it is when the caller keeps a copy.
    pub fn configure(
        self,
        change: impl Fn(&mut TextToSpeechOptions) + Send + Sync + 'static,
    ) -> Self {
        self.wrap_fn(move |mut request, next| {
            change(&mut request.options);
            next.speak(request)
        })
    }

    /// Adds a function around each request. It gets the request and the next client.
    pub fn wrap_fn(
        self,
        call: impl Fn(TextToSpeechRequest, &dyn TextToSpeechClient) -> TextToSpeechStream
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

impl<F> TextToSpeechClient for WithFunction<F>
where
    F: Fn(TextToSpeechRequest, &dyn TextToSpeechClient) -> TextToSpeechStream + Send + Sync,
{
    fn info(&self) -> &ServiceInfo {
        self.next.info()
    }

    fn speak(&self, request: TextToSpeechRequest) -> TextToSpeechStream {
        (self.call)(request, self.next.as_ref())
    }
}

struct Logged(Next);

impl TextToSpeechClient for Logged {
    fn info(&self) -> &ServiceInfo {
        self.0.info()
    }

    fn speak(&self, request: TextToSpeechRequest) -> TextToSpeechStream {
        debug!(letters = request.text.len(), "The speech request starts.");
        trace_private!(text = request.text, options = ?request.options, "What the speech request asks for.");
        self.0.speak(request).watch(LogWatch)
    }
}

struct LogWatch;

impl StreamWatch<TextToSpeechUpdate, TextToSpeechResponse> for LogWatch {
    fn update(&mut self, update: TextToSpeechUpdate) -> BoxFuture<'_, Result<TextToSpeechUpdate>> {
        trace!(kind = %update.kind, parts = update.contents.len(), "A part of the speech.");
        Box::pin(std::future::ready(Ok(update)))
    }

    fn end(
        &mut self,
        end: Result<TextToSpeechResponse>,
    ) -> BoxFuture<'_, Result<TextToSpeechResponse>> {
        match &end {
            Ok(response) => {
                debug!(parts = response.contents.len(), "The speech is ready.");
            }
            Err(error) => warn!(kind = ?error.kind(), "The speech request failed."),
        }
        Box::pin(std::future::ready(end))
    }
}
