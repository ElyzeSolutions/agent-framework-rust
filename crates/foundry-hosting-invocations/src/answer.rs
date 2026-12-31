//! The answer of an agent to one request.

use std::sync::Arc;

use agent_framework_core::Delivery;
use agent_framework_core::types::Error;
use agent_framework_foundry_hosting::{
    ErrorSource, InvalidHostedRequest, ParsedAgentRequest, log_failure,
};
use agent_framework_hosting::web::{events, json};
use axum::response::Response;
use futures_util::{Stream, StreamExt as _, stream};
use http::StatusCode;
use serde_json::json;

use crate::common::{Common, Invoke};
use crate::failure::Failure;
use crate::host::{Host, is_background};
use crate::request::{InvocationRequest, Place};
use crate::routes::{done, event, silence};
use crate::turn::{End, Item, Turn};

impl Invoke for Host {
    fn common(&self) -> &Common {
        &self.common
    }

    async fn answer(
        self: Arc<Self>,
        request: Arc<InvocationRequest>,
        place: Place,
    ) -> Result<Response, Failure> {
        let host = self;
        let input = read(&host, &request).await?;
        // The slot is free again when the turn ends, or when nobody reads the answer.
        let guard = host
            .common
            .turns
            .start_now(&place.id)
            .ok_or_else(Failure::locked)?;
        let is_stream = input.stream.unwrap_or(false);
        let delivery = if is_stream {
            Delivery::Streamed
        } else {
            Delivery::Whole
        };
        let id = Arc::clone(&place.session);
        let silence = silence(&host.common);
        let turn = Turn {
            host,
            request,
            place,
            input,
            delivery,
            guard,
        };
        if is_stream {
            return Ok(events(frames(turn, id), silence));
        }
        let End { text, frames } = whole(turn).await?;
        // Only a turn that waits for the caller has requests.
        let body = if frames.is_empty() {
            json!({"response": text})
        } else {
            json!({"response": text, "requests": frames})
        };
        Ok(json(StatusCode::OK, &body))
    }
}

async fn read(
    host: &Host,
    request: &Arc<InvocationRequest>,
) -> Result<ParsedAgentRequest, Failure> {
    let input = host.read(request).await.map_err(|error| {
        Failure::of_refusal(&error).unwrap_or_else(|| {
            log_failure(
                &host.common.settings.telemetry,
                "Invocations input parser failed",
                &error,
            );
            Failure::preparation()
        })
    })?;
    if input.background == Some(true) {
        let text = "Invocations agent hosting does not support background execution.";
        return Err(Failure::from(&InvalidHostedRequest::new(text)));
    }
    if is_background(&input.options.extra) {
        // The provider would start work that this host never reads.
        let failure = Failure::setup(
            "Provider background cannot be enabled: Invocations agent hosting does not support background execution; remove \
             `background: true` from the parse_input options.",
            ErrorSource::User,
        );
        failure.log();
        return Err(failure);
    }
    Ok(input)
}

async fn whole(turn: Turn) -> Result<End, Failure> {
    let host = Arc::clone(&turn.host);
    let mut work = turn.start();
    while let Some(item) = work.next().await {
        match item {
            Ok(Item::Delta(_)) => {}
            Ok(Item::End(end)) => return end,
            Err(error) => return Err(broken(&host, &error)),
        }
    }
    Err(Failure::invocation())
}

/// The work itself broke, for example in a function of the program that makes an agent.
fn broken(host: &Host, error: &Error) -> Failure {
    log_failure(
        &host.common.settings.telemetry,
        "Invocations agent failed",
        error,
    );
    Failure::invocation()
}

/// The events of a turn. Nothing starts before the first read.
fn frames(turn: Turn, session: Arc<str>) -> impl Stream<Item = String> + Send + 'static {
    let span = tracing::Span::current();
    let host = Arc::clone(&turn.host);
    let work = stream::once(async move { span.in_scope(|| turn.start()) }).flatten();
    work.flat_map(move |item| {
        stream::iter(match item {
            Ok(Item::Delta(text)) => vec![event("delta", &json!({"text": text}))],
            Ok(Item::End(Ok(end))) => {
                let requests = end.frames.iter().map(|frame| event("request_info", frame));
                requests.chain([done(&session)]).collect()
            }
            Ok(Item::End(Err(failure))) => vec![failure.to_event()],
            Err(error) => vec![broken(&host, &error).to_event()],
        })
    })
}
