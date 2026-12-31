//! A model that gives prepared answers.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Error, FinishReason};
use agent_framework_core::{
    CallPurpose, ChatClient, ChatRequest, ChatStream, ClientInfo, Delivery, Emitter, ToolMode,
};

/// The text of the last answer without tools, when a test has not prepared one.
pub const BROKE_OUT: &str = "I broke out of the function invocation loop...";

/// What the fake does with one request.
#[derive(Clone)]
pub enum Reply {
    /// Gives a whole answer. A reader of a stream gets it in parts.
    Whole(ChatResponse),
    /// Gives updates.
    Updates(Vec<ChatResponseUpdate>),
    /// Gives updates, and then the answer that the client made itself.
    Both(Vec<ChatResponseUpdate>, ChatResponse),
    /// Gives updates and fails then.
    Broken(Vec<ChatResponseUpdate>, Error),
    /// Gives updates and is silent then. Only a stop or a drop ends the request.
    Silent(Vec<ChatResponseUpdate>),
    /// Looks at the request first.
    Decide(Arc<dyn Fn(&ChatRequest) -> Reply + Send + Sync>),
}

impl Reply {
    /// An answer that depends on the request.
    pub fn decide<R: Into<Self>>(rule: impl Fn(&ChatRequest) -> R + Send + Sync + 'static) -> Self {
        Self::Decide(Arc::new(move |request| rule(request).into()))
    }
}

impl From<ChatResponse> for Reply {
    fn from(response: ChatResponse) -> Self {
        Self::Whole(response)
    }
}

impl From<Vec<ChatResponseUpdate>> for Reply {
    fn from(updates: Vec<ChatResponseUpdate>) -> Self {
        Self::Updates(updates)
    }
}

impl From<Error> for Reply {
    fn from(error: Error) -> Self {
        Self::Broken(Vec::new(), error)
    }
}

#[derive(Default)]
struct State {
    replies: Mutex<VecDeque<Reply>>,
    finals: Mutex<VecDeque<Reply>>,
    requests: Mutex<Vec<ChatRequest>>,
    open: AtomicUsize,
}

/// A model that gives prepared answers in their order and remembers each request. All copies are the same model.
///
/// Without a prepared answer it says `test response - ` and the text of the last message. A request that allows no tool
/// (`tool_choice` is `none`) gets the next answer of [`FakeClient::with_final`], or [`BROKE_OUT`]. A request that only gives results
/// to the service gets a prepared answer as each other request.
#[derive(Clone, Default)]
pub struct FakeClient {
    state: Arc<State>,
    info: ClientInfo,
}

impl FakeClient {
    /// A model with these answers.
    pub fn new<R: Into<Reply>>(replies: impl IntoIterator<Item = R>) -> Self {
        crate::logs::listen();
        let client = Self::default();
        lock(&client.state.replies).extend(replies.into_iter().map(Into::into));
        client
    }

    /// Adds an answer at the end.
    #[must_use]
    pub fn then(self, reply: impl Into<Reply>) -> Self {
        lock(&self.state.replies).push_back(reply.into());
        self
    }

    /// Adds an answer to a request that allows no tool.
    #[must_use]
    pub fn with_final(self, reply: impl Into<Reply>) -> Self {
        lock(&self.state.finals).push_back(reply.into());
        self
    }

    /// Changes the facts about the client.
    #[must_use]
    pub fn with_info(mut self, info: ClientInfo) -> Self {
        self.info = info;
        self
    }

    /// All requests so far.
    #[must_use]
    pub fn requests(&self) -> Vec<ChatRequest> {
        lock(&self.state.requests).clone()
    }

    /// How many requests came.
    #[must_use]
    pub fn calls(&self) -> usize {
        lock(&self.state.requests).len()
    }

    /// How many requests have not ended yet. A dropped request ended.
    #[must_use]
    pub fn open_requests(&self) -> usize {
        self.state.open.load(Ordering::SeqCst)
    }

    fn next_reply(&self, request: &ChatRequest) -> Reply {
        let choice = request.options.tool_choice.as_ref();
        let has_no_tools = choice.is_some_and(|choice| choice.mode() == ToolMode::None)
            && request.call.purpose != CallPurpose::Settlement;
        if !has_no_tools {
            let reply = lock(&self.state.replies).pop_front();
            return reply.unwrap_or_else(|| echo(request).into());
        }
        if let Some(reply) = lock(&self.state.finals).pop_front() {
            return reply;
        }
        let Some(reply) = lock(&self.state.replies).pop_front() else {
            return echo(request).into();
        };
        let mut response = crate::say(BROKE_OUT);
        response.finish_reason = Some(FinishReason::STOP);
        if let Reply::Whole(reply) = reply {
            response.conversation_id = reply.conversation_id;
        }
        response.into()
    }
}

impl ChatClient for FakeClient {
    fn info(&self) -> &ClientInfo {
        &self.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let client = self.clone();
        ChatStream::generate(|out| async move {
            lock(&client.state.requests).push(request.clone());
            client.state.open.fetch_add(1, Ordering::SeqCst);
            let _open = Open(Arc::clone(&client.state));
            let is_streamed = request.delivery == Delivery::Streamed;
            let out = is_streamed.then_some(out);
            let mut reply = client.next_reply(&request);
            while let Reply::Decide(rule) = reply {
                reply = rule(&request);
            }
            match reply {
                Reply::Whole(response) => {
                    send(response.to_updates(), out.as_ref()).await;
                    Ok(response)
                }
                Reply::Updates(updates) => {
                    let response = ChatResponse::from_updates(updates.clone())?;
                    send(updates, out.as_ref()).await;
                    Ok(response)
                }
                Reply::Both(updates, response) => {
                    send(updates, out.as_ref()).await;
                    Ok(response)
                }
                Reply::Broken(updates, error) => {
                    send(updates, out.as_ref()).await;
                    Err(error)
                }
                Reply::Silent(updates) => {
                    send(updates, out.as_ref()).await;
                    std::future::pending().await
                }
                // The loop above has asked the rule.
                Reply::Decide(_) => Ok(ChatResponse::default()),
            }
        })
    }
}

/// Counts a request as open until it ends or is dropped.
struct Open(Arc<State>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}

fn echo(request: &ChatRequest) -> ChatResponse {
    let last = request
        .messages
        .entries()
        .last()
        .map(|entry| entry.message.text());
    let mut response = crate::say(format!("test response - {}", last.unwrap_or_default()));
    response.finish_reason = Some(FinishReason::STOP);
    response
}

async fn send(updates: Vec<ChatResponseUpdate>, out: Option<&Emitter<ChatResponseUpdate>>) {
    if let Some(out) = out {
        for update in updates {
            out.send(update).await;
        }
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}
