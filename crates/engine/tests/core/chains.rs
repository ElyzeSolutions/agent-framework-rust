//! The parts of a test of a chain of middleware. A run and a model call follow the same rules, so both use the same tests.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content, JsonMap,
    Message, Result, Role,
};
use agent_framework_core::{
    AgentContext, AgentInfo, ChatContext, ChatOptions, ChatRequest, Delivery, Endpoint, Halt,
    Middleware, MiddlewareFuture, Next, ResponseStream, RunRequest, ToolCall, ToolContext,
    ToolError, from_fn,
};
use agent_framework_engine::{Replies, run_middleware};
use agent_framework_testkit::tool;
use futures_util::StreamExt as _;
use serde_json::json;

/// What happened, in order.
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    pub fn add(&self, line: impl Into<String>) {
        self.0.lock().unwrap().push(line.into());
    }

    pub fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
}

/// A list of middleware, the outermost one first.
pub type Chain<C> = Vec<Arc<dyn Middleware<C>>>;

pub type Stream<C> = ResponseStream<<C as Place>::Update, <C as Place>::Response>;

/// A run or a model call.
pub trait Place: Replies<Reply = Stream<Self>> + 'static {
    type Update: Clone + Send + 'static;
    type Response: Clone + PartialEq + std::fmt::Debug + Send + 'static;

    /// A context with one message of the user.
    fn new(text: &str) -> Self;
    fn set_reply(&mut self, reply: Stream<Self>);
    fn change(&mut self, change: impl FnOnce(Stream<Self>) -> Stream<Self>);
    fn delivery(&mut self) -> &mut Delivery;
    fn answer(text: &str) -> Self::Response;
    fn text(response: &Self::Response) -> String;
    fn update(text: &str) -> Self::Update;
    fn update_text(update: &Self::Update) -> String;
}

macro_rules! place {
    ($context:ty, $response:ident, $update:ident, $new:expr) => {
        impl Place for $context {
            type Update = $update;
            type Response = $response;

            fn new(text: &str) -> Self {
                $new(vec![Message::user(text)])
            }
            fn set_reply(&mut self, reply: Stream<Self>) {
                self.reply = Some(reply);
            }
            fn change(&mut self, change: impl FnOnce(Stream<Self>) -> Stream<Self>) {
                self.change_reply(change);
            }
            fn delivery(&mut self) -> &mut Delivery {
                &mut self.request.delivery
            }
            fn answer(text: &str) -> $response {
                $response::new(vec![Message::assistant(text)])
            }
            fn text(response: &$response) -> String {
                response.text()
            }
            fn update(text: &str) -> $update {
                let mut update = $update::text_part(text);
                update.role = Some(Role::ASSISTANT);
                update
            }
            fn update_text(update: &$update) -> String {
                update.text()
            }
        }
    };
}

place!(
    AgentContext,
    AgentResponse,
    AgentResponseUpdate,
    |input: Vec<Message>| { AgentContext::new(agent(), RunRequest::new(input)) }
);
place!(
    ChatContext,
    ChatResponse,
    ChatResponseUpdate,
    |messages: Vec<Message>| {
        ChatContext::new(ChatRequest::new(messages, ChatOptions::default()))
    }
);

pub fn agent() -> AgentInfo {
    AgentInfo {
        name: Some("test_agent".into()),
        ..AgentInfo::default()
    }
}

/// The last step of a chain: it answers with a text, or with updates that log when somebody reads them.
pub struct Answer {
    pub log: Log,
    pub text: &'static str,
    pub updates: &'static [&'static str],
}

/// Answers with one text.
pub fn says(log: &Log, text: &'static str) -> Answer {
    Answer {
        log: log.clone(),
        text,
        updates: &[],
    }
}

/// Answers with two updates.
pub fn streams(log: &Log) -> Answer {
    Answer {
        updates: &["chunk1", "chunk2"],
        ..says(log, "chunk1chunk2")
    }
}

impl<C: Place> Endpoint<C> for Answer {
    fn call<'a>(&'a self, context: &'a mut C) -> MiddlewareFuture<'a, C> {
        if self.updates.is_empty() {
            self.log.add("handler");
            context.set_reply(Stream::<C>::from_response(C::answer(self.text)));
        } else {
            context.set_reply(live::<C>(&self.log, self.updates));
        }
        Box::pin(std::future::ready(Ok(())))
    }
}

/// A stream that logs how far its reader is.
pub fn live<C: Place>(log: &Log, updates: &'static [&'static str]) -> Stream<C> {
    let log = log.clone();
    Stream::<C>::generate(move |out| async move {
        log.add("handler_start");
        for text in updates {
            out.send(C::update(text)).await;
        }
        log.add("handler_end");
        Ok(C::answer(&updates.concat()))
    })
}

/// Logs before and after the rest of the chain.
pub fn logs<C: Place>(log: &Log, name: &'static str) -> Arc<dyn Middleware<C>> {
    let log = log.clone();
    Arc::new(from_fn(move |context: &mut C, next: Next<'_, C>| {
        let log = log.clone();
        Box::pin(async move {
            log.add(format!("{name}_before"));
            next.run(context).await?;
            log.add(format!("{name}_after"));
            Ok(())
        })
    }))
}

/// The same as [`logs`], as a type of its own.
pub struct Logs {
    pub log: Log,
    pub name: &'static str,
}

impl<C: agent_framework_core::Stage> Middleware<C> for Logs {
    fn handle<'a>(&'a self, context: &'a mut C, next: Next<'a, C>) -> MiddlewareFuture<'a, C> {
        Box::pin(async move {
            self.log.add(format!("{}_before", self.name));
            next.run(context).await?;
            self.log.add(format!("{}_after", self.name));
            Ok(())
        })
    }
}

/// Does nothing before and nothing after.
pub struct Pass;

impl<C: agent_framework_core::Stage> Middleware<C> for Pass {
    fn handle<'a>(&'a self, context: &'a mut C, next: Next<'a, C>) -> MiddlewareFuture<'a, C> {
        Box::pin(async move { next.run(context).await })
    }
}

/// Stops the chain, before or after its rest.
pub fn stops<C: Place>(is_after: bool) -> Arc<dyn Middleware<C>> {
    Arc::new(from_fn(move |context: &mut C, next: Next<'_, C>| {
        Box::pin(async move {
            if is_after {
                next.run(context).await?;
            }
            Err(Halt::Stop)
        })
    }))
}

/// Runs the chain and reads the whole answer.
pub async fn whole<C: Place>(chain: Chain<C>, end: &Answer) -> Option<C::Response> {
    whole_of(chain, end, &mut C::new("test")).await
}

/// Runs the chain with this context and reads the whole answer.
pub async fn whole_of<C: Place>(
    chain: Chain<C>,
    end: &Answer,
    context: &mut C,
) -> Option<C::Response> {
    *context.delivery() = Delivery::Whole;
    let reply = run_middleware(&chain, end, context).await.unwrap()?;
    Some(reply.finish().await.unwrap())
}

/// Runs the chain and reads each update. `None`: nobody made a stream.
pub async fn read<C: Place>(chain: Chain<C>, end: &Answer) -> Option<(Vec<String>, C::Response)> {
    let mut context = C::new("test");
    let mut stream = run_middleware(&chain, end, &mut context).await.unwrap()?;
    let mut updates = Vec::new();
    while let Some(update) = stream.next().await {
        updates.push(C::update_text(&update.unwrap()));
    }
    Some((updates, stream.finish().await.unwrap()))
}

/// A call of a tool with the argument `name`.
pub fn tool_call(name: &str) -> ToolCall {
    let function = tool("test_function", &["name"], |_| "never".to_owned());
    let arguments: JsonMap = [("name".to_owned(), json!(name))].into_iter().collect();
    ToolCall::new(function, arguments, ToolContext::default())
}

/// The last step of a chain around a tool.
pub struct Gives {
    pub log: Log,
    /// `None`: it fails.
    pub text: Option<&'static str>,
}

/// The last step gives this text.
pub fn gives(log: &Log, text: &'static str) -> Gives {
    Gives {
        log: log.clone(),
        text: Some(text),
    }
}

impl Endpoint<ToolCall> for Gives {
    fn call<'a>(&'a self, call: &'a mut ToolCall) -> MiddlewareFuture<'a, ToolCall> {
        self.log.add("handler");
        let end = match self.text {
            Some(text) => {
                call.output = Some(vec![Content::text(text)]);
                Ok(())
            }
            None => Err(ToolError::message("tool failed")),
        };
        Box::pin(std::future::ready(end))
    }
}

/// Runs a chain around a tool.
pub async fn around(
    chain: Chain<ToolCall>,
    end: &Gives,
    call: &mut ToolCall,
) -> Result<(), ToolError> {
    Next::new(&chain, end).run(call).await
}

/// The text of the result of a call.
pub fn output(call: &ToolCall) -> Option<String> {
    let contents = call.output.as_ref()?;
    Some(contents.iter().filter_map(Content::as_text).collect())
}
