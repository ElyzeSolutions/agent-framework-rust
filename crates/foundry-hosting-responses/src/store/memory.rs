//! Answers in memory.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::JsonMap;
use agent_framework_foundry_hosting::StoreResult;

use super::{
    ItemPage, ResponseOwner, ResponseStore, conversation_of, exists, id_of, missing, output_of,
    without_copies,
};

type Key = (Option<Arc<str>>, String);

/// Answers in the memory of this process, for tests. The oldest ones go when there are too many.
pub struct MemoryResponses {
    largest: usize,
    all: Mutex<All>,
}

#[derive(Default)]
struct All {
    answers: HashMap<Key, Answer>,
    order: VecDeque<Key>,
    items: HashMap<Key, JsonMap>,
    conversations: HashMap<Key, Vec<String>>,
}

struct Answer {
    /// `None` after a delete. The items stay for the answers that go on from here.
    response: Option<JsonMap>,
    conversation: Option<String>,
    history: Vec<String>,
    input: Vec<String>,
    output: Vec<String>,
}

impl fmt::Debug for MemoryResponses {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let all = self.all();
        f.debug_struct("MemoryResponses")
            .field("answers", &all.answers.len())
            .field("items", &all.items.len())
            .field("conversations", &all.conversations.len())
            .finish_non_exhaustive()
    }
}

impl Default for MemoryResponses {
    fn default() -> Self {
        Self::new(10_000)
    }
}

fn key(owner: &ResponseOwner, id: &str) -> Key {
    (owner.user.clone(), id.to_owned())
}

impl All {
    fn keep<'a>(
        &mut self,
        owner: &ResponseOwner,
        items: impl IntoIterator<Item = &'a JsonMap>,
    ) -> Vec<String> {
        let mut ids = Vec::new();
        for item in items {
            let id = id_of(item);
            if !id.is_empty() {
                self.items.insert(key(owner, id), item.clone());
                ids.push(id.to_owned());
            }
        }
        ids
    }

    fn live(&self, owner: &ResponseOwner, id: &str) -> Option<&Answer> {
        let answer = self.answers.get(&key(owner, id));
        answer.filter(|answer| answer.response.is_some())
    }

    fn drop_oldest(&mut self) {
        let Some(oldest) = self.order.pop_front() else {
            return;
        };
        let Some(answer) = self.answers.remove(&oldest) else {
            return;
        };
        let (user, id) = oldest;
        // Items of the history belong to an older answer, or to a later one that has them too.
        for item in answer.input.into_iter().chain(answer.output) {
            self.items.remove(&(user.clone(), item));
        }
        self.leave_conversation(user, &id, answer.conversation);
    }

    /// Takes an answer out of the list of its conversation. An empty list goes.
    fn leave_conversation(
        &mut self,
        user: Option<Arc<str>>,
        id: &str,
        conversation: Option<String>,
    ) {
        let Some(conversation) = conversation else {
            return;
        };
        let key = (user, conversation);
        if let Some(ids) = self.conversations.get_mut(&key) {
            ids.retain(|known| known != id);
            if ids.is_empty() {
                self.conversations.remove(&key);
            }
        }
    }
}

impl MemoryResponses {
    /// Keeps up to this number of answers, of all users together.
    #[must_use]
    pub fn new(largest: usize) -> Self {
        Self {
            largest: largest.max(1),
            all: Mutex::default(),
        }
    }

    fn all(&self) -> MutexGuard<'_, All> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn create_now(
        &self,
        owner: &ResponseOwner,
        response: JsonMap,
        input: &[JsonMap],
        history: Vec<String>,
    ) -> StoreResult<()> {
        let mut all = self.all();
        let id = id_of(&response).to_owned();
        let key = key(owner, &id);
        // The id of a deleted answer is not free again, because its items can still be a part of other answers.
        if all.answers.contains_key(&key) {
            return Err(exists());
        }
        let input = all.keep(owner, input);
        let output = all.keep(owner, output_of(&response));
        let conversation = conversation_of(&response).map(str::to_owned);
        if let Some(conversation) = conversation.clone() {
            let conversation = (owner.user.clone(), conversation);
            all.conversations.entry(conversation).or_default().push(id);
        }
        let answer = Answer {
            response: Some(response),
            conversation,
            history,
            input,
            output,
        };
        all.answers.insert(key.clone(), answer);
        all.order.push_back(key);
        while all.answers.len() > self.largest {
            all.drop_oldest();
        }
        Ok(())
    }

    fn history_now(
        &self,
        owner: &ResponseOwner,
        previous: Option<&str>,
        conversation: Option<&str>,
        limit: Option<usize>,
    ) -> Vec<String> {
        let all = self.all();
        let conversation = conversation.and_then(|id| all.conversations.get(&key(owner, id)));
        let conversation = conversation.into_iter().flatten().map(String::as_str);
        let mut ids = Vec::new();
        for id in previous.into_iter().chain(conversation) {
            if let Some(answer) = all.live(owner, id) {
                let parts = [&answer.history, &answer.input, &answer.output];
                ids.extend(parts.into_iter().flatten().cloned());
            }
        }
        without_copies(ids, limit)
    }
}

impl ResponseStore for MemoryResponses {
    fn create<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        response: JsonMap,
        input: Vec<JsonMap>,
        history: Vec<String>,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move { self.create_now(owner, response, &input, history) })
    }

    fn get<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<Option<JsonMap>>> {
        Box::pin(async move {
            let all = self.all();
            Ok(all
                .live(owner, id)
                .and_then(|answer| answer.response.clone()))
        })
    }

    fn update<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        response: JsonMap,
    ) -> BoxFuture<'a, StoreResult<()>> {
        Box::pin(async move {
            let mut all = self.all();
            let id = id_of(&response).to_owned();
            all.live(owner, &id).ok_or_else(missing)?;
            let output = all.keep(owner, output_of(&response));
            let answer = all.answers.get_mut(&key(owner, &id)).ok_or_else(missing)?;
            answer.output = output;
            answer.response = Some(response);
            Ok(())
        })
    }

    fn delete<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
    ) -> BoxFuture<'a, StoreResult<bool>> {
        Box::pin(async move {
            let mut all = self.all();
            let answer = all.answers.get_mut(&key(owner, id));
            let Some(answer) = answer.filter(|answer| answer.response.is_some()) else {
                return Ok(false);
            };
            answer.response = None;
            let conversation = answer.conversation.take();
            all.leave_conversation(owner.user.clone(), id, conversation);
            Ok(true)
        })
    }

    fn input_items<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        id: &'a str,
        page: ItemPage,
    ) -> BoxFuture<'a, StoreResult<Option<Vec<JsonMap>>>> {
        Box::pin(async move {
            let all = self.all();
            let Some(answer) = all.live(owner, id) else {
                return Ok(None);
            };
            let ids = answer.history.iter().chain(&answer.input).cloned();
            let ids = page.of(ids.collect());
            let items = ids.iter().filter_map(|id| all.items.get(&key(owner, id)));
            Ok(Some(items.cloned().collect()))
        })
    }

    fn items<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        ids: &'a [String],
    ) -> BoxFuture<'a, StoreResult<Vec<Option<JsonMap>>>> {
        Box::pin(async move {
            let all = self.all();
            let items = ids.iter().map(|id| all.items.get(&key(owner, id)).cloned());
            Ok(items.collect())
        })
    }

    fn history<'a>(
        &'a self,
        owner: &'a ResponseOwner,
        previous: Option<&'a str>,
        conversation: Option<&'a str>,
        limit: Option<usize>,
    ) -> BoxFuture<'a, StoreResult<Vec<String>>> {
        Box::pin(async move { Ok(self.history_now(owner, previous, conversation, limit)) })
    }
}
