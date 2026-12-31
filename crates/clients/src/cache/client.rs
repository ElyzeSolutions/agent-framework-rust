//! A client that looks into the cache first.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{
    BoxFuture, CacheStore, CallPurpose, ChatClient, ChatRequest, ChatStream, ClientInfo, StopToken,
};
use futures_util::StreamExt as _;
use serde_json::Value;
use tracing::{debug, warn};

use super::CacheScope;
use super::entry::{Entry, can_keep};
use super::key::{KeyParts, key};

type Rule = dyn Fn(&ChatRequest) -> bool + Send + Sync;

/// Keeps the answers of a client. The same request gets the same answer again, without the model.
///
/// The key is a hash of the messages, all options, the tools, the provider and its model, and the [`CacheScope`]. **The scope says
/// who shares an answer.** Values of the program, for example the person of the run, are not in the messages, so the cache cannot see
/// them: a value that can change the answer must be in the scope.
///
/// These requests go to the model as without a cache:
///
/// - The request continues a conversation that the service keeps, or work that is not finished. The service knows more than the key.
/// - The scope has no value for the request, or the rule of [`when`](Self::when) says no.
///
/// These answers are not kept: an answer that failed, was stopped, was cut at the limit of tokens, or was refused by the model or by a
/// content filter; an answer with a question to a person; and an answer that belongs to a conversation of the service.
///
/// Two equal requests at the same time both go to the model. When the store fails, the cache writes a warning, and the model answers.
/// An answer from the cache has the token counts of its first request.
pub struct CachedClient(Arc<Inner>);

struct Inner {
    next: Arc<dyn ChatClient>,
    store: Arc<dyn CacheStore>,
    scope: CacheScope,
    key_values: Vec<Value>,
    rule: Option<Arc<Rule>>,
    keeps_updates: bool,
}

impl CachedClient {
    /// Keeps the answers of this client in this store.
    pub fn new(
        next: impl ChatClient + 'static,
        store: impl CacheStore + 'static,
        scope: CacheScope,
    ) -> Self {
        Self(Arc::new(Inner {
            next: Arc::new(next),
            store: Arc::new(store),
            scope,
            key_values: Vec::new(),
            rule: None,
            keeps_updates: false,
        }))
    }

    fn change(self, change: impl FnOnce(&mut Inner)) -> Self {
        // Nobody has a second reference before the first request.
        let mut inner = Arc::try_unwrap(self.0).unwrap_or_else(|shared| shared.copy());
        change(&mut inner);
        Self(Arc::new(inner))
    }

    /// Adds values to each key, for example the version of your instructions. Clients with different values share nothing.
    #[must_use]
    pub fn with_key_values(self, values: Vec<Value>) -> Self {
        self.change(|inner| inner.key_values = values)
    }

    /// Uses the cache only for requests that pass this rule.
    #[must_use]
    pub fn when(self, rule: impl Fn(&ChatRequest) -> bool + Send + Sync + 'static) -> Self {
        self.change(|inner| inner.rule = Some(Arc::new(rule)))
    }

    /// Keeps each part of a stream as it came. Without it, a reader of a kept answer gets one update for each message.
    #[must_use]
    pub fn keep_updates(self) -> Self {
        self.change(|inner| inner.keeps_updates = true)
    }
}

impl fmt::Debug for CachedClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CachedClient")
            .field("scope", &self.0.scope)
            .field("keeps_updates", &self.0.keeps_updates)
            .finish_non_exhaustive()
    }
}

impl Inner {
    fn copy(&self) -> Self {
        Self {
            next: Arc::clone(&self.next),
            store: Arc::clone(&self.store),
            scope: self.scope.clone(),
            key_values: self.key_values.clone(),
            rule: self.rule.clone(),
            keeps_updates: self.keeps_updates,
        }
    }

    /// The key of a request. `None`: the request does not use the cache.
    fn key(&self, request: &ChatRequest) -> Option<String> {
        if request.options.conversation_id.is_some()
            || request.options.continuation_token.is_some()
            || request.call.purpose == CallPurpose::Settlement
            || self.rule.as_ref().is_some_and(|rule| !rule(request))
        {
            return None;
        }
        let parts = KeyParts {
            scope: self.scope.of(request)?,
            key_values: &self.key_values,
            has_updates: self.keeps_updates,
        };
        match key(request, self.next.info(), &parts) {
            Ok(key) => Some(key),
            Err(error) => {
                warn!(kind = ?error.kind(), "The request has no key for the cache.");
                None
            }
        }
    }

    async fn read(&self, key: &str) -> Option<Entry> {
        let bytes = match self.store.get(key).await {
            Ok(bytes) => bytes?,
            Err(error) => {
                warn!(kind = ?error.kind(), "The cache of answers cannot be read.");
                return None;
            }
        };
        let entry = serde_json::from_slice(&bytes);
        if entry.is_err() {
            // The error of the reader could show a part of the answer.
            warn!("An entry of the cache of answers has a wrong form.");
        }
        entry.ok()
    }

    async fn write(&self, key: &str, entry: &Entry) {
        let written = match serde_json::to_vec(entry) {
            Ok(bytes) => self.store.set(key, bytes).await,
            Err(error) => Err(error.into()),
        };
        if let Err(error) = written {
            warn!(kind = ?error.kind(), "The cache of answers cannot be written.");
        }
    }
}

impl ChatClient for CachedClient {
    fn info(&self) -> &ClientInfo {
        self.0.next.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let Some(key) = self.0.key(&request) else {
            return self.0.next.respond(request);
        };
        let inner = Arc::clone(&self.0);
        let caller = request.call.stop.clone();
        let stop = StopToken::new();
        let mut stream = ChatStream::generate_with(stop.clone(), |out| async move {
            let entry = stop.guard(async { Ok(inner.read(&key).await) }).await?;
            if let Some(entry) = entry {
                debug!("The answer comes from the cache.");
                let is_streamed = request.delivery == agent_framework_core::Delivery::Streamed;
                let (response, updates) = entry.open();
                let updates = is_streamed.then(|| updates.unwrap_or_else(|| response.to_updates()));
                for update in updates.into_iter().flatten() {
                    out.send(update).await;
                }
                return Ok(response);
            }
            let mut reply = inner.next.respond(request);
            reply.follow(&stop);
            let mut updates = inner.keeps_updates.then(Vec::new);
            while let Some(update) = reply.next().await {
                let update = update?;
                if let Some(updates) = &mut updates {
                    updates.push(update.clone());
                }
                out.send(update).await;
            }
            let response = reply.finish().await?;
            if can_keep(&response) {
                let entry = Entry::new(&response, updates);
                // The answer is complete. A stop now ends only the wait for the store.
                let write = async {
                    inner.write(&key, &entry).await;
                    Ok(())
                };
                let _ = stop.guard(write).await;
            }
            Ok(response)
        });
        stream.follow(&caller);
        stream
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.0.next.close()
    }
}
