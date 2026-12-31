//! Reads the events of a body while they come.

use agent_framework_core::ChatStream;
use agent_framework_transport::Body;
use futures_util::{FutureExt as _, StreamExt as _};
use serde::de::IgnoredAny;

use super::AnswerContext;
use super::collector::Collector;
use super::errors::interrupted;
use super::json::RawJson;
use super::parser::{End, Parser};
use super::sse::{Event, EventReader};

pub(super) fn read(mut body: Body, context: AnswerContext) -> ChatStream {
    ChatStream::generate(|out| async move {
        let mut reader = EventReader::default();
        let mut parser = Parser::new(context);
        let mut collector = Collector::default();
        let mut events = Vec::new();
        while parser.end() != End::Reached {
            let mut is_last = false;
            let mut cause = None;
            match body.next().await {
                Some(Ok(part)) => reader.read(&part, &mut events),
                Some(Err(error)) => {
                    is_last = true;
                    cause = Some(error);
                }
                None => {
                    is_last = true;
                    // Half an event says nothing. The error below says what happened.
                    events.extend(reader.finish().filter(is_whole));
                }
            }
            for event in events.drain(..) {
                let data = event.data.trim_ascii();
                if data.starts_with(DONE) {
                    is_last = true;
                    break;
                }
                // Some gateways keep the connection alive with an event that says nothing.
                if data.is_empty() && event.name != "error" {
                    continue;
                }
                let update = parser.read(&RawJson(event.data), &event.name)?;
                collector.add(&update)?;
                out.send(update).await;
                if parser.end() == End::Reached {
                    break;
                }
            }
            // An answer that ended before its first event is complete when its body ends in order.
            let is_complete = match parser.end() {
                End::Reached => true,
                End::Known => cause.is_none(),
                End::Open => false,
            };
            if is_last && !is_complete {
                return Err(interrupted(parser.interrupted(), cause));
            }
            if is_last {
                break;
            }
        }
        // The rest is at most the mark of the end. When it is read, the connection can be used again. What goes wrong now changes
        // nothing, because the answer is complete.
        for _ in 0..8 {
            if !matches!(body.next().now_or_never(), Some(Some(Ok(_)))) {
                break;
            }
        }
        collector.finish(&parser.addresses)
    })
}

/// The mark that some services send after the last event.
const DONE: &[u8] = b"[DONE]";

fn is_whole(event: &Event) -> bool {
    serde_json::from_slice::<IgnoredAny>(&event.data).is_ok()
}
