//! One request for images.

use agent_framework_core::BoxFuture;
use agent_framework_core::telemetry::{Telemetry, names};
use agent_framework_core::types::{Content, Message, Result, Role};
use agent_framework_media::ServiceInfo;
use agent_framework_media::image::{ImageGenerator, ImageRequest, ImageResponse};
use tracing::Instrument as _;

use super::names::{IMAGE_HEIGHT, IMAGE_WIDTH, OUTPUT_TYPE, REQUEST_OPTIONS};
use super::{ObservedMedia, open_options, start};
use crate::content;
use crate::operation::{Operation, Start, fault};

impl ImageGenerator for ObservedMedia<dyn ImageGenerator> {
    fn info(&self) -> &ServiceInfo {
        self.0.info()
    }

    fn generate(&self, request: ImageRequest) -> BoxFuture<'_, Result<ImageResponse>> {
        let telemetry = Telemetry::of(&request.call.values);
        if !telemetry.is_on() {
            return self.0.generate(request);
        }
        let telemetry = telemetry.clone();
        Box::pin(async move {
            let mut operation = begin(&telemetry, self.info(), &request);
            let span = operation.span().clone();
            let work = span.in_scope(|| self.0.generate(request));
            let answer = work.instrument(span).await;
            operation.stop_clock();
            match &answer {
                Ok(response) => answered(&mut operation, response),
                Err(error) => {
                    if let Some(error) = fault(error) {
                        operation.failed(error);
                    }
                }
            }
            answer
        })
    }
}

fn begin(telemetry: &Telemetry, info: &ServiceInfo, request: &ImageRequest) -> Operation {
    let options = &request.options;
    let start = Start {
        choices: options.count,
        ..start(info, options.model.as_deref())
    };
    let operation = Operation::start(telemetry, &start);
    let span = operation.span();
    span.record(OUTPUT_TYPE, "image");
    if let Some(size) = options.size {
        span.record(IMAGE_WIDTH, i64::from(size.width));
        span.record(IMAGE_HEIGHT, i64::from(size.height));
    }
    if operation.shows_content() {
        let prompt = Some(&request.prompt).filter(|prompt| !prompt.is_empty());
        let prompt = prompt.map(|prompt| Content::text(prompt.as_str()));
        let parts = prompt.into_iter().chain(request.originals.iter().cloned());
        let message = Message::new(Role::USER, parts.collect());
        // Safe in a span: `messages` is here only when the switch for private data is on.
        span.record(names::INPUT_MESSAGES, content::messages([&message], None));
        if let Some(options) = open_options(&options.extra) {
            // Safe in a span: `options` is here only when the switch for private data is on.
            span.record(REQUEST_OPTIONS, options);
        }
    }
    operation
}

fn answered(operation: &mut Operation, response: &ImageResponse) {
    if let Some(usage) = &response.usage_details {
        operation.used(usage);
    }
    if operation.shows_content() && !response.contents.is_empty() {
        let message = Message::new(Role::ASSISTANT, response.contents.clone());
        let messages = content::messages([&message], None);
        // Safe in a span: `messages` is here only when the switch for private data is on.
        operation.span().record(names::OUTPUT_MESSAGES, messages);
    }
}
