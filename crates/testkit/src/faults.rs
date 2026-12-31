//! Chat middleware that makes a model fail, watches its requests, or refuses them as a strict service does.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, Error, ErrorKind, Message, Result,
};
use agent_framework_core::{
    BoxFuture, ChatContext, ChatRequest, Halt, Middleware, MiddlewareFuture, Next, StreamWatch,
};

/// Where a [`Fault`] stops the model.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Request,
    AfterUpdates(u32),
    End,
}

/// Makes some model calls fail. The calls count from 1, and a request that only gives results counts too. All copies count together.
#[derive(Clone)]
pub struct Fault {
    numbers: Vec<u32>,
    place: Place,
    error: Error,
    calls: Arc<AtomicU32>,
}

impl Fault {
    /// These calls fail before the service sees them. The error is `model down`.
    pub fn at(numbers: impl IntoIterator<Item = u32>) -> Self {
        Self {
            numbers: numbers.into_iter().collect(),
            place: Place::Request,
            error: Error::other("model down"),
            calls: Arc::default(),
        }
    }

    /// This call fails after so many updates. The error is `stream died`.
    #[must_use]
    pub fn after_updates(number: u32, updates: u32) -> Self {
        Self {
            place: Place::AfterUpdates(updates),
            error: Error::other("stream died"),
            ..Self::at([number])
        }
    }

    /// This call gives all updates and then no answer. The error is `final response died`.
    #[must_use]
    pub fn at_end(number: u32) -> Self {
        Self {
            place: Place::End,
            error: Error::other("final response died"),
            ..Self::at([number])
        }
    }

    /// Fails with another error.
    #[must_use]
    pub fn with(mut self, error: Error) -> Self {
        self.error = error;
        self
    }

    /// How many calls came.
    #[must_use]
    pub fn calls(&self) -> u32 {
        self.calls.load(Ordering::SeqCst)
    }
}

impl Middleware<ChatContext> for Fault {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            let number = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            let is_hit = self.numbers.contains(&number);
            if is_hit && self.place == Place::Request {
                return Err(Halt::Fail(self.error.clone()));
            }
            next.run(context).await?;
            if is_hit {
                let left = match self.place {
                    Place::AfterUpdates(updates) => updates,
                    _ => u32::MAX,
                };
                let error = self.error.clone();
                context.change_reply(|reply| reply.watch(Cut { left, error }));
            }
            Ok(())
        })
    }
}

/// Ends a stream with an error after some updates, or at its end.
struct Cut {
    left: u32,
    error: Error,
}

impl StreamWatch<ChatResponseUpdate, ChatResponse> for Cut {
    fn update(&mut self, update: ChatResponseUpdate) -> BoxFuture<'_, Result<ChatResponseUpdate>> {
        let result = if self.left == 0 {
            Err(self.error.clone())
        } else {
            self.left -= 1;
            Ok(update)
        };
        Box::pin(std::future::ready(result))
    }

    fn end(&mut self, _end: Result<ChatResponse>) -> BoxFuture<'_, Result<ChatResponse>> {
        Box::pin(std::future::ready(Err(self.error.clone())))
    }
}

/// Remembers each request at its place in the chain, also one that fails later. All copies are the same recorder.
#[derive(Clone, Default)]
pub struct Requests(Arc<Mutex<Vec<ChatRequest>>>);

impl Requests {
    /// A recorder without a request.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// All requests since the last [`clear`](Self::clear).
    #[must_use]
    pub fn all(&self) -> Vec<ChatRequest> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The last request.
    ///
    /// # Panics
    ///
    /// No request came.
    #[must_use]
    #[expect(clippy::expect_used, reason = "only tests call this")]
    pub fn last(&self) -> ChatRequest {
        self.all().pop().expect("a request came")
    }

    /// Forgets the requests.
    pub fn clear(&self) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

impl Middleware<ChatContext> for Requests {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        let mut requests = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        requests.push(context.request.clone());
        drop(requests);
        Box::pin(async move { next.run(context).await })
    }
}

/// Refuses a request as a strict service does: each call needs one result directly behind it.
#[derive(Clone, Copy, Default)]
pub struct StrictPairs;

impl Middleware<ChatContext> for StrictPairs {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            if let Some(problem) = broken_pair(context.request.messages.visible()) {
                let error = Error::new(ErrorKind::ChatClientInvalidRequest, problem);
                return Err(Halt::Fail(error));
            }
            next.run(context).await
        })
    }
}

/// Why a strict service refuses these messages.
pub fn broken_pair<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Option<String> {
    let mut open: HashSet<&str> = HashSet::new();
    let (mut calls, mut results) = (HashSet::new(), HashSet::new());
    for message in messages {
        let is_control = |content: &&Content| content.type_name().starts_with("function_approval_");
        let visible = message
            .contents
            .iter()
            .filter(|content| !is_control(content));
        let visible: Vec<_> = visible.collect();
        let has_only_results = visible
            .iter()
            .all(|content| content.as_function_result().is_some());
        if !open.is_empty() && (visible.is_empty() || !has_only_results) {
            let role = &message.role;
            return Some(format!(
                "The calls {open:?} need their results before this {role} message."
            ));
        }
        for content in visible {
            if let Some(call) = content.as_function_call() {
                if !calls.insert(call.call_id.as_str()) {
                    return Some(format!("The call '{}' is there two times.", call.call_id));
                }
                open.insert(&call.call_id);
            } else if let Some(result) = content.as_function_result() {
                if !results.insert(result.call_id.as_str()) {
                    return Some(format!("The call '{}' has two results.", result.call_id));
                }
                if !open.remove(result.call_id.as_str()) {
                    return Some(format!("The result '{}' has no call.", result.call_id));
                }
            }
        }
    }
    (!open.is_empty()).then(|| format!("The calls {open:?} have no result."))
}
