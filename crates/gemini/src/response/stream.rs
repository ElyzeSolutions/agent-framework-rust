//! Reads the events of an answer while they come.

use std::sync::Arc;

use agent_framework_core::types::{
    ChatResponseJoiner, Content, ContentKind, Error, ErrorKind, Result,
};
use agent_framework_core::{ChatStream, Emitter};
use agent_framework_transport::{Body, Event, EventReader};
use futures_util::StreamExt as _;
use serde_json::{Map, Value};

use super::continuation::{Tokens, add_usage, clear_finish, goes_on, token, usage};
use super::{CHAT, Reader, confirmed, invalid, late_usage, stuck, unreadable};
use crate::client::Call;

/// How often the client connects again without a new event between.
const RECONNECTS: u32 = 3;

/// Reads the body of the first answer, and the ones that continue it.
pub(crate) fn read(first: Body, call: Call) -> ChatStream {
    ChatStream::generate(|out| async move {
        let client = Arc::clone(&call.client);
        let mut answer = Answer {
            reader: Reader {
                signatures: &client.signatures,
                model: call.model.clone(),
            },
            out,
            joiner: ChatResponseJoiner::new(),
            before: Map::new(),
            piece: Piece::default(),
            owes_usage: false,
            has_events: false,
        };
        let mut body = first;
        let mut failures = 0;
        // The token that this body began with.
        let mut start: Option<String> = None;
        let mut followed = Tokens::default();
        loop {
            let end = answer.read(&mut body, call.may_go_on).await;
            let piece = answer.next_piece();
            if piece.is_finished {
                // What goes wrong after the last event changes nothing.
                answer.show_late_usage().await?;
                return confirmed(answer.joiner.finish()?, false);
            }
            let is_same = piece.token.is_some() && piece.token == start;
            if piece.has_progress && !is_same {
                failures = 0;
            }
            if end.is_ok() && !answer.has_events {
                return Err(invalid("the stream has no event"));
            }
            let token = match (&end, piece.token) {
                // The body broke before a newer token came, so the same piece can come again.
                (Err(_), Some(token)) if call.may_go_on && is_same => token,
                (_, Some(token)) if call.may_go_on => {
                    followed.follow(&token)?;
                    token
                }
                // Nothing came, so the same piece can come again.
                (Err(_), _) if !piece.has_progress && start.is_some() => {
                    start.clone().unwrap_or_default()
                }
                _ => {
                    end?;
                    // A text without a reason for its end is worth something. A call is not.
                    return confirmed(answer.joiner.finish()?, false);
                }
            };
            if let Err(error) = end {
                may_try_again(&mut failures, error)?;
            }
            body = loop {
                match call.send(Some(&token)).await {
                    Ok(body) => break body,
                    Err(error) => may_try_again(&mut failures, error)?,
                }
            };
            start = Some(token);
        }
    })
}

/// Counts a failure. A refusal of the service stays one, however often the client asks.
fn may_try_again(failures: &mut u32, error: Error) -> Result<()> {
    *failures += 1;
    if *failures > RECONNECTS || error.kind() != ErrorKind::ChatClient {
        return Err(error);
    }
    tracing::warn!(failures, "the stream broke and goes on from its last token");
    Ok(())
}

struct Answer<'a> {
    reader: Reader<'a>,
    out: Emitter<agent_framework_core::types::ChatResponseUpdate>,
    joiner: ChatResponseJoiner,
    /// The tokens of the pieces before this one.
    before: Map<String, Value>,
    piece: Piece,
    /// The last counts did not go out.
    owes_usage: bool,
    /// Something in the form of a stream came.
    has_events: bool,
}

/// One body.
#[derive(Default)]
struct Piece {
    token: Option<String>,
    usage: Map<String, Value>,
    has_progress: bool,
    /// The whole answer is complete.
    is_finished: bool,
}

impl Answer<'_> {
    async fn read(&mut self, body: &mut Body, may_go_on: bool) -> Result<()> {
        let mut reader = EventReader::default();
        let mut events = Vec::new();
        while let Some(part) = body.next().await {
            let part = part.map_err(|error| CHAT.no_answer(error))?;
            let read = reader.read(&part, &mut events);
            read.map_err(|error| CHAT.no_answer(error))?;
            for event in events.drain(..) {
                self.add(&event, may_go_on).await?;
            }
        }
        // The last event can be cut. It counts only when it is complete.
        if let Some(event) = reader.finish()
            && serde_json::from_slice::<Value>(&event.data).is_ok()
        {
            self.add(&event, may_go_on).await?;
        }
        Ok(())
    }

    async fn add(&mut self, event: &Event, may_go_on: bool) -> Result<()> {
        self.has_events = true;
        let data = event.data.trim_ascii();
        // Some gateways keep the connection alive with an empty event, or say `[DONE]` at the end.
        if data.is_empty() || data == b"[DONE]" {
            return Ok(());
        }
        let value: Value = serde_json::from_slice(data).map_err(unreadable)?;
        if let Some(error) = CHAT.inside(&value) {
            return Err(error);
        }
        self.show(value, may_go_on).await
    }

    async fn show(&mut self, mut event: Value, may_go_on: bool) -> Result<()> {
        let token = token(&event).map(str::to_owned);
        // A content without a token would come a second time after an older token.
        if token.is_some() || event.pointer("/candidates/0/content/parts").is_some() {
            self.piece.token = token;
        }
        self.piece.has_progress = true;
        let counts = usage(&event);
        let has_counts = !counts.is_empty();
        if has_counts {
            self.piece.usage = counts;
        }
        if may_go_on && goes_on(&event) {
            clear_finish(&mut event);
        }
        add_usage(&mut event, &self.before);
        let update = self.reader.update(event);
        self.piece.is_finished |= update.finish_reason.is_some();
        // Only the event with the reason for the end shows its counts.
        let is_usage = |content: &Content| matches!(content.kind, ContentKind::Usage(_));
        let has_usage = update.contents.iter().any(is_usage);
        self.owes_usage = (has_counts || self.owes_usage) && !has_usage;
        self.joiner.push(update.clone())?;
        self.out.send(update).await;
        Ok(())
    }

    /// Shows the counts of an event that came without the reason for the end, when it is the last one with counts.
    async fn show_late_usage(&mut self) -> Result<()> {
        if !std::mem::take(&mut self.owes_usage) {
            return Ok(());
        }
        let mut counts = Value::Object(Map::new());
        add_usage(&mut counts, &self.before);
        if let Some(update) = late_usage(&counts) {
            self.joiner.push(update.clone())?;
            self.out.send(update).await;
        }
        Ok(())
    }

    /// Ends the piece and adds its tokens to the ones before.
    fn next_piece(&mut self) -> Piece {
        let mut piece = std::mem::take(&mut self.piece);
        let mut sum = Value::Object(Map::new());
        add_usage(&mut sum, &std::mem::take(&mut piece.usage));
        add_usage(&mut sum, &self.before);
        self.before = usage(&sum);
        piece
    }
}
