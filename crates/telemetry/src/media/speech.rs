//! One request to write down speech, or to read a text aloud.

use std::sync::Arc;

use agent_framework_core::telemetry::metrics::TIME_TO_FIRST_CHUNK;
use agent_framework_core::telemetry::{Telemetry, names};
use agent_framework_core::types::{Content, JsonMap, Message, Role, UsageDetails};
use agent_framework_core::{Delivery, ResponseStream, StopToken};
use agent_framework_media::ServiceInfo;
use agent_framework_media::speech::{
    SpeechToTextClient, SpeechToTextRequest, SpeechToTextResponse, SpeechToTextStream,
    TextToSpeechClient, TextToSpeechRequest, TextToSpeechResponse, TextToSpeechStream,
};
use futures_util::StreamExt as _;

use super::names::{OUTPUT_TYPE, REQUEST_OPTIONS};
use super::{ObservedMedia, open_options, start};
use crate::content;
use crate::operation::{Operation, fault, seconds_since};

impl SpeechToTextClient for ObservedMedia<dyn SpeechToTextClient> {
    fn info(&self) -> &ServiceInfo {
        self.0.info()
    }

    fn listen(&self, request: SpeechToTextRequest) -> SpeechToTextStream {
        let telemetry = Telemetry::of(&request.call.values);
        if !telemetry.is_on() {
            return self.0.listen(request);
        }
        let call = Call {
            telemetry: telemetry.clone(),
            info: self.info().clone(),
            model: request.options.model.clone(),
            output: "text",
            is_streamed: request.delivery == Delivery::Streamed,
            extra: request.options.extra.clone(),
        };
        let next = Arc::clone(&self.0);
        observed(call, move || next.listen(request))
    }
}

impl TextToSpeechClient for ObservedMedia<dyn TextToSpeechClient> {
    fn info(&self) -> &ServiceInfo {
        self.0.info()
    }

    fn speak(&self, request: TextToSpeechRequest) -> TextToSpeechStream {
        let telemetry = Telemetry::of(&request.call.values);
        if !telemetry.is_on() {
            return self.0.speak(request);
        }
        let call = Call {
            telemetry: telemetry.clone(),
            info: self.info().clone(),
            model: request.options.model.clone(),
            output: "speech",
            is_streamed: request.delivery == Delivery::Streamed,
            extra: request.options.extra.clone(),
        };
        let next = Arc::clone(&self.0);
        observed(call, move || next.speak(request))
    }
}

/// What is known before the request.
struct Call {
    telemetry: Telemetry,
    info: ServiceInfo,
    model: Option<String>,
    /// What the model makes.
    output: &'static str,
    is_streamed: bool,
    extra: JsonMap,
}

impl Call {
    fn begin(&self) -> Operation {
        let start = start(&self.info, self.model.as_deref());
        let operation = Operation::start(&self.telemetry, &start);
        let span = operation.span();
        // Safe in a span: `output` is a kind of result.
        span.record(OUTPUT_TYPE, self.output);
        if self.is_streamed {
            span.record(names::STREAM, true);
        }
        if operation.shows_content()
            && let Some(options) = open_options(&self.extra)
        {
            // Safe in a span: `options` is here only when the switch for private data is on.
            span.record(REQUEST_OPTIONS, options);
        }
        operation
    }
}

/// What an answer tells.
trait Answer {
    fn id(&self) -> Option<&str>;
    fn model(&self) -> Option<&str>;
    fn usage(&self) -> Option<&UsageDetails>;
    /// The words. Sound is too long for a span.
    fn words(&self) -> Option<&[Content]>;
}

impl Answer for SpeechToTextResponse {
    fn id(&self) -> Option<&str> {
        self.response_id.as_deref()
    }

    fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    fn usage(&self) -> Option<&UsageDetails> {
        self.usage_details.as_ref()
    }

    fn words(&self) -> Option<&[Content]> {
        Some(&self.contents)
            .filter(|words| !words.is_empty())
            .map(Vec::as_slice)
    }
}

impl Answer for TextToSpeechResponse {
    fn id(&self) -> Option<&str> {
        self.response_id.as_deref()
    }

    fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    fn usage(&self) -> Option<&UsageDetails> {
        self.usage_details.as_ref()
    }

    fn words(&self) -> Option<&[Content]> {
        None
    }
}

/// Does the work in the span of the request. When the reader leaves early, only the time is told.
fn observed<U, F>(
    call: Call,
    work: impl FnOnce() -> ResponseStream<U, F> + Send + 'static,
) -> ResponseStream<U, F>
where
    U: Send + 'static,
    F: Answer + Send + Sync + 'static,
{
    let stop = StopToken::new();
    let outer = stop.clone();
    ResponseStream::generate_with(stop, |out| async move {
        // The first value is the last one that is dropped, so the span ends after the ones inside.
        let mut operation = call.begin();
        let span = operation.span().clone();
        let inner = span.in_scope(work);
        let mut inner = inner.scope(move || span.clone().entered());
        inner.follow(&outer);
        let mut is_first = call.is_streamed;
        while let Some(update) = inner.next().await {
            // The error comes again at the end.
            let Ok(update) = update else { break };
            if std::mem::take(&mut is_first) {
                let seconds = seconds_since(operation.began());
                let span = operation.span();
                span.record(names::TIME_TO_FIRST_CHUNK, seconds);
                operation.measure(&TIME_TO_FIRST_CHUNK, seconds, None);
            }
            out.send(update).await;
        }
        let end = inner.finish().await;
        operation.stop_clock();
        match &end {
            Ok(answer) => answered(&mut operation, answer),
            Err(error) => {
                if let Some(error) = fault(error) {
                    operation.failed(error);
                }
            }
        }
        end
    })
}

fn answered(operation: &mut Operation, answer: &impl Answer) {
    operation.answered(answer.id(), answer.model(), None);
    if let Some(usage) = answer.usage() {
        operation.used(usage);
    }
    if operation.shows_content()
        && let Some(words) = answer.words()
    {
        let message = Message::new(Role::ASSISTANT, words.to_vec());
        let messages = content::messages([&message], None);
        // Safe in a span: `messages` is here only when the switch for private data is on.
        operation.span().record(names::OUTPUT_MESSAGES, messages);
    }
}
