//! From the answer of an agent to events for the browser.

use agent_framework_core::AgentStream;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{AgentResponseUpdate, ContentKind, Result};
use futures_core::Stream;
use futures_util::{StreamExt as _, stream};
use uuid::Uuid;

use crate::types::{
    AssistantMessageContent, AssistantMessageItem, AssistantMessageTextDelta, ThreadItem,
    ThreadItemAddedEvent, ThreadItemDoneEvent, ThreadItemUpdatedEvent, ThreadStreamEvent,
};

/// Makes the id of an item of a kind, for example `msg`.
pub type NewId = dyn Fn(&str) -> String + Send + Sync;

/// Makes events for the browser of an answer: a new message, each piece of its text, and the complete message.
///
/// An answer without an update and without a text gives no event. An error of the run is the last item, and the message is then not
/// complete. Send [`ErrorEvent`](crate::types::ErrorEvent) with a text of your own, never the text of the error.
///
/// Without `new_id`, the id is `msg_` and 32 random letters.
pub fn stream_agent_response(
    answer: AgentStream,
    thread_id: &str,
    new_id: Option<&NewId>,
) -> impl Stream<Item = Result<ThreadStreamEvent>> + Send + use<> {
    mark_feature_used(features::CHATKIT);
    let id = new_id.map_or_else(
        || format!("msg_{}", Uuid::new_v4().simple()),
        |new_id| new_id("msg"),
    );
    let message = ThreadItem::new(id, thread_id, AssistantMessageItem::default());
    let start = Growing {
        message,
        text: String::new(),
        is_shown: false,
    };
    let steps = stream::unfold(Some((answer, start)), |state| async move {
        let (mut answer, mut growing) = state?;
        match answer.next().await {
            Some(Ok(update)) => {
                let events = growing.add(&update).into_iter().map(Ok).collect::<Vec<_>>();
                Some((events, Some((answer, growing))))
            }
            Some(Err(error)) => Some((vec![Err(error)], None)),
            None => {
                let events = match answer.finish().await {
                    Ok(response) => growing.end(&response.text()).into_iter().map(Ok).collect(),
                    Err(error) => vec![Err(error)],
                };
                Some((events, None))
            }
        }
    });
    steps.flat_map(stream::iter)
}

/// The message so far.
struct Growing {
    message: ThreadItem,
    text: String,
    is_shown: bool,
}

impl Growing {
    fn show(&mut self) -> Option<ThreadStreamEvent> {
        let is_new = !std::mem::replace(&mut self.is_shown, true);
        let item = is_new.then(|| self.message.clone());
        item.map(|item| ThreadItemAddedEvent { item }.into())
    }

    fn add(&mut self, update: &AgentResponseUpdate) -> Vec<ThreadStreamEvent> {
        let mut events: Vec<_> = self.show().into_iter().collect();
        for content in &update.contents {
            if let ContentKind::Text(body) = &content.kind {
                events.push(self.grow(&body.text));
            }
        }
        events
    }

    fn grow(&mut self, delta: &str) -> ThreadStreamEvent {
        self.text.push_str(delta);
        let delta = AssistantMessageTextDelta {
            content_index: 0,
            delta: delta.to_owned(),
        };
        let event = ThreadItemUpdatedEvent {
            item_id: self.message.id.clone(),
            update: delta.into(),
        };
        event.into()
    }

    /// A model that sends its answer in one body gives no update, only the text at the end.
    fn end(mut self, whole: &str) -> Vec<ThreadStreamEvent> {
        let mut events = Vec::new();
        if !self.is_shown && !whole.is_empty() {
            events.extend(self.show());
            events.push(self.grow(whole));
        }
        if self.is_shown {
            let content = Some(self.text).filter(|text| !text.is_empty());
            let content = content.map(AssistantMessageContent::new);
            let content = content.into_iter().collect();
            self.message.kind = AssistantMessageItem { content }.into();
            events.push(ThreadItemDoneEvent { item: self.message }.into());
        }
        events
    }
}
