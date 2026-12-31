//! What a history saves.

use std::sync::Arc;

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{History, MessageFilter, SaveContext, Session, keys};

use super::Providers;
use crate::history::without_deferred_results;

/// The messages of a run or of one model call.
#[derive(Debug, Clone, Copy, Default)]
pub struct SavedPart<'a> {
    /// The messages of the providers, each list with the id of its provider.
    pub context: &'a [(Arc<str>, Vec<Message>)],
    /// The new messages: from the caller, or the results of tools for this model call.
    pub input: &'a [Message],
    /// The answer.
    pub answer: &'a [Message],
}

impl Providers {
    /// Saves one model call in all histories, in the reverse order. The loop uses it when each call is saved.
    ///
    /// `input_saved` runs one time, see [`after_run`](Self::after_run).
    ///
    /// # Errors
    ///
    /// A store failed. The ones that are left do not save.
    pub async fn save_histories(
        &self,
        session: &Session,
        part: SavedPart<'_>,
        input_saved: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<()> {
        for history in self.histories().rev() {
            self.save(history, session, part, input_saved).await?;
        }
        Ok(())
    }

    /// Saves all messages in one step, so a store never has a question without its answer.
    pub(super) async fn save(
        &self,
        history: &History,
        session: &Session,
        part: SavedPart<'_>,
        input_saved: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<()> {
        let messages = self.messages_for(history, session, part);
        if !messages.is_empty() {
            history.store.save(session, &messages).await?;
        }
        if self
            .last_needed()
            .is_some_and(|last| std::ptr::eq(last, history))
        {
            input_saved()?;
        }
        Ok(())
    }

    /// The history after whose save the session need not keep the run any more: all histories that the model reads have it then. A store
    /// that is only written helps no later run, so it counts only when the model reads none.
    ///
    /// They save in the reverse order, so the first one in the list is the last one. `None`: no history saves the input.
    fn last_needed(&self) -> Option<&History> {
        let mut writes = self.histories().filter(|history| history.save_input);
        let written = writes.next()?;
        let read = self.histories().find(|history| history.load);
        Some(read.unwrap_or(written))
    }

    /// The messages that a history saves.
    pub(super) fn messages_for(
        &self,
        history: &History,
        session: &Session,
        part: SavedPart<'_>,
    ) -> Vec<Message> {
        let mut messages = Vec::new();
        for (id, context) in part.context {
            if self.saves_context(history, id) {
                messages.extend_from_slice(context);
            }
        }
        if history.save_input {
            let filter = history.filter_input.as_ref();
            messages.extend(MessageFilter::apply(filter, part.input.to_vec()));
        }
        if history.save_answers {
            // A store that is only written, for example for an audit, gets the whole answer.
            let is_partial =
                history.load && history.save_input && session.contains(keys::DEFERRED_RESULTS);
            let answers = if is_partial {
                without_deferred_results(part.answer)
            } else {
                part.answer.to_vec()
            };
            let filter = history.filter_answers.as_ref();
            messages.extend(MessageFilter::apply(filter, answers));
        }
        messages
    }

    /// A history never saves again what it loaded. What another history loaded was saved before too, so it needs an explicit name.
    fn saves_context(&self, history: &History, id: &str) -> bool {
        id != history.store.id()
            && match &history.save_context {
                SaveContext::No => false,
                SaveContext::All => !self.histories().any(|other| other.store.id() == id),
                SaveContext::Of(ids) => ids.iter().any(|known| known == id),
            }
    }
}
