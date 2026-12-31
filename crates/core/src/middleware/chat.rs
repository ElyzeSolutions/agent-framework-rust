//! The context of one model call.

use agent_framework_types::{ChatResponse, Result};

use super::{Halt, Stage};
use crate::{ChatRequest, ChatStream, Compaction, RunControl, Session, Values};

/// One model call, as chat middleware sees it.
///
/// A change of the messages counts for this call only. The run keeps its own list, and the next call starts from it.
///
/// A change of the options and of their tools stays for the later calls of the run. So set a value, and do not add to it in each call:
/// a text that middleware adds to the instructions each time is there two times in the second call.
#[non_exhaustive]
pub struct ChatContext {
    /// The messages, the options, and the place of the call in the run.
    pub request: ChatRequest,
    /// Makes the messages smaller after all middleware, right before the request goes out.
    pub compaction: Compaction,
    /// The session of the run.
    pub session: Option<Session>,
    /// Steers the run.
    pub control: RunControl,
    /// The reply. It is empty before `next.run(..)`. Set it without `next` to answer without the model.
    pub reply: Option<ChatStream>,
    /// Data that the chat middleware of this call share.
    pub metadata: Values,
}

impl Stage for ChatContext {
    type Halt = Halt;
}

impl ChatContext {
    /// Starts the context of a call outside of a run.
    #[must_use]
    pub fn new(request: ChatRequest) -> Self {
        Self {
            request,
            compaction: Compaction::default(),
            session: None,
            control: RunControl::default(),
            reply: None,
            metadata: Values::new(),
        }
    }

    /// Reads the whole reply, for a middleware that needs the complete answer before it goes on. A reader of the stream waits so
    /// long. There is no answer when nobody made a reply yet.
    ///
    /// # Errors
    ///
    /// The request failed.
    pub async fn response(&mut self) -> Result<Option<ChatResponse>> {
        let Some(reply) = self.reply.take() else {
            return Ok(None);
        };
        let response = match reply.finish().await {
            Ok(response) => response,
            Err(error) => {
                // The error stays the reply. A middleware that forgets it does not hide it from the reader.
                self.reply = Some(ChatStream::from_error(error.clone()));
                return Err(error);
            }
        };
        // The answer is whole, but a reader of a stream must still get its text.
        self.reply = Some(ChatStream::from_response_with(
            response.clone(),
            ChatResponse::to_updates,
        ));
        Ok(Some(response))
    }

    /// Changes the reply on its way out, for example with [`watch`](ChatStream::watch). Live text stays live.
    pub fn change_reply(&mut self, change: impl FnOnce(ChatStream) -> ChatStream) {
        self.reply = self.reply.take().map(change);
    }
}
