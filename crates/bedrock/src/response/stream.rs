//! Reads the events of a body while they come.

use agent_framework_aws::FrameReader;
use agent_framework_core::types::{ChatResponseJoiner, Result};
use agent_framework_core::{ChatStream, confirm_answer};
use agent_framework_transport::{Body, ServiceError};
use futures_util::{FutureExt as _, StreamExt as _};
use serde_json::Value;

use super::AnswerContext;
use super::errors::{Interrupted, failed, interrupted, unreadable};
use super::events::{End, Events};

/// Reads the events of a body with a status of success. The final answer is all updates together.
///
/// The stream ends with an error when the service sends one, and also when the body ends before the answer does. Such an error has
/// [`Interrupted`] as a detail. The updates before it are not a complete answer.
///
/// An answer with a call for this program must also end with a reason that fits a call. A filter, a guardrail or a limit is an error of
/// the kind [`ResponseInvalidated`](agent_framework_core::types::ErrorKind::ResponseInvalidated).
pub fn read_events(mut body: Body, context: AnswerContext) -> ChatStream {
    ChatStream::generate(|out| async move {
        let mut seen = Interrupted {
            request_id: context.request_id.clone(),
            events: 0,
        };
        let mut reader = FrameReader::default();
        let mut events = Events::new(context);
        let mut joiner = ChatResponseJoiner::new();
        while events.end != End::Reached {
            match body.next().await {
                Some(Ok(part)) => reader.push(&part),
                Some(Err(cause)) => return Err(interrupted(seen, Some(cause))),
                None if events.end == End::Known && !reader.is_cut() => break,
                None => return Err(interrupted(seen, None)),
            }
            while events.end != End::Reached {
                let next = next_event(&mut reader);
                let Some((name, event)) = next.map_err(|error| error.with_detail(seen.clone()))?
                else {
                    break;
                };
                let update = events.read(&name, event);
                let update = update.map_err(|error| error.with_detail(seen.clone()))?;
                seen.events += 1;
                if let Some(update) = update {
                    joiner.push(update.clone())?;
                    out.send(update).await;
                }
            }
        }
        // When the end of the body is read, the connection can be used again. What goes wrong now changes nothing, because the
        // answer is complete.
        for _ in 0..8 {
            if !matches!(body.next().now_or_never(), Some(Some(Ok(_)))) {
                break;
            }
        }
        // Only `messageStop` leads here.
        confirm_answer(joiner.finish()?, true)
    })
}

/// The next event that is complete: its name and its data.
fn next_event(reader: &mut FrameReader) -> Result<Option<(String, Value)>> {
    let broken = "Bedrock sent a stream that cannot be read";
    let frame = reader.next_frame();
    let frame =
        frame.map_err(|error| unreadable(format!("{broken}: {error}")).with_source(error))?;
    let Some(frame) = frame else {
        return Ok(None);
    };
    if let Some(failure) = frame.failure() {
        let cause = ServiceError::default().with_code(Some(failure.code));
        return Err(failed(cause.with_message(Some(failure.message))));
    }
    let name = frame.event_type().unwrap_or_default().to_owned();
    let event = serde_json::from_slice(&frame.payload);
    let event =
        event.map_err(|error| unreadable(format!("{broken}: {error}")).with_source(error))?;
    Ok(Some((name, event)))
}
