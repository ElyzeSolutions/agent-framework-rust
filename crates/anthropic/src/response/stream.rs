//! Reads the events of a body while they come.

use agent_framework_aws::FrameReader;
use agent_framework_core::Emitter;
use agent_framework_core::types::{
    ChatResponse, ChatResponseJoiner, ChatResponseUpdate, Error, Result,
};
use agent_framework_transport::{Body, Event, EventReader};
use futures_util::{FutureExt as _, StreamExt as _};

use super::errors::{interrupted, invalidated_by, invalidated_without_end, no_answer};
use super::events::Events;
use super::frames;
use super::json::RawJson;
use super::{AnswerContext, Framing};

/// One answer of the service.
pub(crate) struct Turn {
    pub(crate) response: ChatResponse,
    /// The service sent something that this answer does not have.
    pub(crate) has_loss: bool,
}

/// The mark that some gateways send after the last event.
const DONE: &[u8] = b"[DONE]";

pub(crate) async fn read_turn(
    mut body: Body,
    context: AnswerContext,
    out: &Emitter<ChatResponseUpdate>,
) -> Result<Turn> {
    let mut cutter = match context.framing {
        Framing::ServerSentEvents => Cutter::Lines(EventReader::default()),
        Framing::AwsEventStream => Cutter::Frames(FrameReader::default()),
    };
    let mut events = Events::new(context);
    let mut joiner = ChatResponseJoiner::new();
    let mut cut = Vec::new();
    let mut is_last = false;
    while !is_last && !events.has_ended {
        let part = body.next().await;
        let problem = match part {
            Some(Ok(part)) => cutter.read(&part, &mut cut).err(),
            Some(Err(error)) => Some(no_answer(error)),
            None => {
                is_last = true;
                cut.extend(cutter.finish());
                None
            }
        };
        // What came before a problem is good, and the reader gets it.
        for event in cut.drain(..) {
            let data = event.data.trim_ascii();
            if data.starts_with(DONE) {
                is_last = true;
                break;
            }
            if data.is_empty() {
                continue;
            }
            let update = events.read(RawJson(event.data), &event.name);
            if let Some(update) = update.map_err(|error| stopped(&events, error))? {
                joiner.push(update.clone())?;
                out.send(update).await;
            }
            if events.has_ended {
                break;
            }
        }
        if let Some(error) = problem.filter(|_| !events.has_ended) {
            let error = error.with_detail(events.seen.clone());
            return Err(stopped(&events, error));
        }
    }
    if !events.has_ended {
        if events.has_local_call {
            return Err(invalidated_without_end().with_detail(events.seen));
        }
        // Some gateways leave out the last event. The reason says that the answer is complete.
        if events.stop_reason.is_none() {
            return Err(interrupted(events.seen));
        }
    }
    // When the end of the body is read, the connection can be used again. What goes wrong now changes nothing.
    for _ in 0..8 {
        if !matches!(body.next().now_or_never(), Some(Some(Ok(_)))) {
            break;
        }
    }
    let mut response = joiner.finish()?;
    events.complete(&mut response);
    Ok(Turn {
        response,
        has_loss: events.has_loss,
    })
}

/// A program can have seen a call for one of its tools. It must know that the call is not valid any more.
fn stopped(events: &Events, error: Error) -> Error {
    let is_said = error.kind() == agent_framework_core::types::ErrorKind::ResponseInvalidated;
    if events.has_local_call && !is_said {
        invalidated_by(error)
    } else {
        error
    }
}

enum Cutter {
    Lines(EventReader),
    Frames(FrameReader),
}

impl Cutter {
    fn read(&mut self, part: &[u8], events: &mut Vec<Event>) -> Result<()> {
        match self {
            Self::Lines(reader) => {
                reader.read(part, events);
                Ok(())
            }
            Self::Frames(reader) => frames::read(reader, part, events),
        }
    }

    /// The last event, when only its empty line is missing. Half of an event says nothing.
    fn finish(&mut self) -> Option<Event> {
        match self {
            Self::Lines(reader) => reader.finish().filter(|event| {
                serde_json::from_slice::<serde::de::IgnoredAny>(&event.data).is_ok()
            }),
            Self::Frames(reader) => {
                if reader.is_cut() {
                    tracing::debug!("the body ended inside of a frame");
                }
                None
            }
        }
    }
}
