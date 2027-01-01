//! Reads the events of a body while they come.

use agent_framework_core::ResponseStream;
use agent_framework_core::types::{Error, Result};
use agent_framework_transport::{Body, Event, EventReader};
use futures_util::{FutureExt as _, StreamExt as _};
use serde::de::IgnoredAny;

use super::errors::{Interrupted, interrupted};
use super::json::RawJson;

/// How far an answer is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// More must come.
    Open,
    /// The answer is complete when the body ends in order. More events can still come.
    Known,
    /// The last event came.
    Reached,
}

/// Turns the events of one answer into updates, and the updates into the final answer.
pub(crate) trait ReadEvents: Send + 'static {
    type Update: Send + 'static;
    type Answer: Send + 'static;

    /// Reads one event. `name` is its name outside of the JSON. An event can say nothing.
    ///
    /// # Errors
    ///
    /// The event is an error of the service, or it is not readable.
    fn read(&mut self, json: &RawJson, name: &str) -> Result<Option<Self::Update>>;

    /// The mark after the last event came.
    fn done(&mut self) {}

    fn end(&self) -> End;

    /// What to say when the body ends here.
    fn interrupted(&self) -> Interrupted;

    /// Gives the final answer.
    fn finish(self) -> Result<Self::Answer>;

    /// Changes an error for the caller.
    fn explain(&self, error: Error) -> Error {
        error
    }
}

pub(crate) fn read<P: ReadEvents>(
    mut body: Body,
    mut parser: P,
) -> ResponseStream<P::Update, P::Answer> {
    ResponseStream::generate(|out| async move {
        let mut reader = EventReader::default();
        let mut events = Vec::new();
        while parser.end() != End::Reached {
            let mut is_last;
            let mut cause = None;
            match body.next().await {
                Some(Ok(part)) => {
                    cause = reader.read(&part, &mut events).err();
                    is_last = cause.is_some();
                }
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
                    parser.done();
                    is_last = true;
                    break;
                }
                // Some gateways keep the connection alive with an event that says nothing.
                if data.is_empty() && event.name != "error" {
                    continue;
                }
                let update = parser.read(&RawJson(event.data), &event.name);
                if let Some(update) = update.map_err(|error| parser.explain(error))? {
                    out.send(update).await;
                }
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
                let error = interrupted(parser.interrupted(), cause);
                return Err(parser.explain(error));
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
        parser.finish()
    })
}

/// The mark that some services send after the last event.
const DONE: &[u8] = b"[DONE]";

fn is_whole(event: &Event) -> bool {
    serde_json::from_slice::<IgnoredAny>(&event.data).is_ok()
}
