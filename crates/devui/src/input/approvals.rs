//! The questions for a person that are open now.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::Content;

/// The most open questions. Then the oldest one goes, and its answer has no effect.
const MOST: usize = 10_000;

/// A conversation, if the run had one, and the id of the question.
type Key = (Option<String>, String);

/// The open approval requests of all conversations.
///
/// An answer names only the question. The call always comes from here, never from the request of the caller. An answer counts one time,
/// and only in the conversation that got the question. A question of a run without a conversation takes only an answer without one.
#[derive(Default)]
pub struct Approvals(Mutex<Rows>);

#[derive(Default)]
struct Rows {
    /// The number of the question, and the question. Nothing when two different calls came with the same id: then nobody knows which
    /// one the person saw.
    open: HashMap<Key, (u64, Option<Content>)>,
    order: BTreeMap<u64, Key>,
    next: u64,
}

impl std::fmt::Debug for Approvals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Approvals")
            .field("open", &self.len())
            .finish()
    }
}

impl Approvals {
    /// No open questions.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn rows(&self) -> MutexGuard<'_, Rows> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The number of open questions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows().open.len()
    }

    /// Nobody waits for an answer.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The question with this id is open in this conversation.
    #[must_use]
    pub fn is_open(&self, conversation: Option<&str>, id: &str) -> bool {
        self.rows().open.contains_key(&key(conversation, id))
    }

    /// Remembers a question that goes to the screen. Any other content, and a question without an id, changes nothing.
    pub fn track(&self, conversation: Option<&str>, question: &Content) {
        let Some(request) = question
            .as_approval_request()
            .filter(|request| !request.id.is_empty())
        else {
            return;
        };
        let key = key(conversation, &request.id);
        let mut rows = self.rows();
        if let Some((_, open)) = rows.open.get_mut(&key) {
            let same = open.as_ref().and_then(Content::as_approval_request);
            if same != Some(request) {
                tracing::warn!(
                    request_id = request.id,
                    "two calls ask with the same id, so no answer counts"
                );
                *open = None;
            }
            return;
        }
        let number = rows.next;
        rows.next += 1;
        rows.order.insert(number, key.clone());
        rows.open.insert(key, (number, Some(question.clone())));
        while rows.open.len() > MOST {
            let Some((_, oldest)) = rows.order.pop_first() else {
                break;
            };
            rows.open.remove(&oldest);
        }
    }

    /// Reads answers. All questions that they use are closed together, and only when the whole reading works.
    pub(super) fn answer<T, E>(
        &self,
        conversation: Option<&str>,
        read: impl FnOnce(&mut Answering<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut rows = self.rows();
        let mut answering = Answering {
            rows: &rows,
            conversation,
            used: Vec::new(),
        };
        let result = read(&mut answering)?;
        for key in answering.used {
            if let Some((number, _)) = rows.open.remove(&key) {
                rows.order.remove(&number);
            }
        }
        Ok(result)
    }

    /// Forgets the questions of a conversation.
    pub(crate) fn forget(&self, conversation: &str) {
        let mut rows = self.rows();
        let is_other = |key: &Key| key.0.as_deref() != Some(conversation);
        rows.open.retain(|key, _| is_other(key));
        rows.order.retain(|_, key| is_other(key));
    }
}

fn key(conversation: Option<&str>, id: &str) -> Key {
    (conversation.map(str::to_owned), id.to_owned())
}

/// The questions that the answers of one request use.
pub(super) struct Answering<'a> {
    rows: &'a Rows,
    conversation: Option<&'a str>,
    used: Vec<Key>,
}

impl Answering<'_> {
    /// The answer for the agent, with the call of the question. Nothing when the question is not open here.
    pub(super) fn answer(&mut self, id: &str, approved: bool) -> Option<Content> {
        let refused = |reason: &str| {
            // Safe in a log: `reason` is a text of this file.
            tracing::warn!(
                request_id = id,
                reason,
                "an answer to a question has no effect"
            );
            None
        };
        if self.used.iter().any(|(_, used)| used == id) {
            return refused("the request answers it two times");
        }
        let own = key(self.conversation, id);
        let general = key(None, id);
        let is_open = |key: &Key| self.rows.open.contains_key(key);
        if self.conversation.is_some() && is_open(&own) && is_open(&general) {
            return refused("a question with this id is open with and without a conversation");
        }
        let Some((_, question)) = self.rows.open.get(&own) else {
            return refused("no question with this id is open in this conversation");
        };
        let Some(question) = question else {
            return refused("two calls asked with this id");
        };
        let answer = question.to_approval_response(approved).ok()?;
        self.used.push(own);
        Some(answer)
    }
}
