//! The layers around an image generator.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use tracing::{debug, warn};

use super::{ImageGenerator, ImageOptions, ImageRequest, ImageResponse};
use crate::private::trace_private;
use crate::{Layers, ServiceInfo};

type Next = Arc<dyn ImageGenerator>;

impl Layers<dyn ImageGenerator> {
    /// Starts with the generator that does the work.
    pub fn new(generator: impl ImageGenerator + 'static) -> Self {
        Self::around(Arc::new(generator))
    }

    /// Changes the options of each request. The request of the caller stays as it is when the caller keeps a copy.
    pub fn configure(self, change: impl Fn(&mut ImageOptions) + Send + Sync + 'static) -> Self {
        self.wrap_fn(move |mut request, next| {
            change(&mut request.options);
            next.generate(request)
        })
    }

    /// Adds a function around each request. It gets the request and the next generator.
    pub fn wrap_fn<F>(self, call: F) -> Self
    where
        F: for<'a> Fn(ImageRequest, &'a dyn ImageGenerator) -> BoxFuture<'a, Result<ImageResponse>>
            + Send
            + Sync
            + 'static,
    {
        self.layer(move |next| Arc::new(WithFunction { next, call }))
    }

    /// Writes each request to the log: `debug` without the prompt and the options, `trace`
    /// with them when the program also allows private data in its [`Telemetry`](agent_framework_core::telemetry::Telemetry).
    pub fn logged(self) -> Self {
        self.layer(|next| Arc::new(Logged(next)))
    }
}

struct WithFunction<F> {
    next: Next,
    call: F,
}

impl<F> ImageGenerator for WithFunction<F>
where
    F: for<'a> Fn(ImageRequest, &'a dyn ImageGenerator) -> BoxFuture<'a, Result<ImageResponse>>
        + Send
        + Sync,
{
    fn info(&self) -> &ServiceInfo {
        self.next.info()
    }

    fn generate(&self, request: ImageRequest) -> BoxFuture<'_, Result<ImageResponse>> {
        (self.call)(request, self.next.as_ref())
    }
}

struct Logged(Next);

impl ImageGenerator for Logged {
    fn info(&self) -> &ServiceInfo {
        self.0.info()
    }

    fn generate(&self, request: ImageRequest) -> BoxFuture<'_, Result<ImageResponse>> {
        Box::pin(async move {
            let count = request.originals.len();
            debug!(count, "The image request starts.");
            trace_private!(prompt = request.prompt, options = ?request.options, "What the image request asks for.");
            let answer = self.0.generate(request).await;
            match &answer {
                Ok(response) => debug!(count = response.contents.len(), "The images are ready."),
                Err(error) => warn!(kind = ?error.kind(), "The image request failed."),
            }
            answer
        })
    }
}
