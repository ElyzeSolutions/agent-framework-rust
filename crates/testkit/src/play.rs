//! Plays one run of the tool loop.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Content, Message, Result};
use agent_framework_core::{
    ChatClient, ChatOptions, Delivery, MiddlewareSet, Session, Tool, ToolChoice, share,
};
use agent_framework_engine::{
    LoopAnswer, LoopConfig, LoopRequest, LoopStream, RunSession, ToolLoop,
};
use futures_util::StreamExt as _;

use crate::FakeClient;

/// One run of the loop with a fake model. The input is `hello`, and the limit is two model calls with tools.
pub struct Play {
    client: Arc<dyn ChatClient>,
    config: LoopConfig,
    request: LoopRequest,
}

/// What a run gave to a reader of its stream.
pub struct Played {
    /// The updates.
    pub updates: Vec<ChatResponseUpdate>,
    /// The end of the run.
    pub end: Result<LoopAnswer>,
}

impl Play {
    /// A run with this model and these options.
    #[must_use]
    pub fn new(client: &FakeClient, options: ChatOptions) -> Self {
        Self::with_client(client.clone(), options)
    }

    /// A run with another client, for example with a layer around the fake.
    #[must_use]
    pub fn with_client(client: impl ChatClient + 'static, options: ChatOptions) -> Self {
        let mut config = LoopConfig::default();
        config.limits.model_calls = 2;
        Self {
            client: share(client, |it| it),
            config,
            request: LoopRequest::new(vec![Message::user("hello")], options),
        }
    }

    /// Changes the settings of the loop.
    #[must_use]
    pub fn config(mut self, change: impl FnOnce(&mut LoopConfig)) -> Self {
        change(&mut self.config);
        self
    }

    /// Changes the request.
    #[must_use]
    pub fn request(mut self, change: impl FnOnce(&mut LoopRequest)) -> Self {
        change(&mut self.request);
        self
    }

    /// Uses a session of the caller.
    #[must_use]
    pub fn session(self, session: &Session) -> Self {
        self.request(|request| request.session = RunSession::Caller(session.clone()))
    }

    /// Adds middleware to the request.
    #[must_use]
    pub fn middleware(self, middleware: MiddlewareSet) -> Self {
        self.request(|request| request.middleware.extend(middleware))
    }

    /// Changes the input.
    #[must_use]
    pub fn messages(self, messages: Vec<Message>) -> Self {
        self.request(|request| request.messages = messages.into())
    }

    /// Opens the stream.
    ///
    /// # Errors
    ///
    /// A setting makes no sense.
    pub fn open(self, delivery: Delivery) -> Result<LoopStream> {
        let tool_loop = ToolLoop::new(self.client, self.config)?;
        Ok(tool_loop.run(self.request.with_delivery(delivery)))
    }

    /// Runs without updates.
    ///
    /// # Errors
    ///
    /// The run failed.
    pub async fn whole(self) -> Result<LoopAnswer> {
        in_time(self.open(Delivery::Whole)?.finish()).await
    }

    /// Runs and reads each update.
    pub async fn stream(self) -> Played {
        let mut updates = Vec::new();
        let mut stream = match self.open(Delivery::Streamed) {
            Ok(stream) => stream,
            Err(error) => {
                return Played {
                    updates,
                    end: Err(error),
                };
            }
        };
        let end = in_time(async {
            while let Some(update) = stream.next().await {
                updates.push(update?);
            }
            stream.finish().await
        });
        let end = end.await;
        Played { updates, end }
    }

    /// Runs in both ways. `is_streamed` says how; the updates of a whole answer are empty.
    pub async fn run(self, is_streamed: bool) -> Played {
        if is_streamed {
            return self.stream().await;
        }
        Played {
            updates: Vec::new(),
            end: self.whole().await,
        }
    }
}

impl Played {
    /// The answer.
    ///
    /// # Panics
    ///
    /// The run failed.
    #[must_use]
    pub fn response(&self) -> &ChatResponse {
        match &self.end {
            Ok(answer) => &answer.response,
            #[expect(clippy::panic, reason = "only tests call this")]
            Err(error) => panic!("the run failed: {error}"),
        }
    }

    /// All parts of all updates.
    pub fn contents(&self) -> impl Iterator<Item = &Content> {
        self.updates.iter().flat_map(|update| &update.contents)
    }

    /// The type names of all parts of all updates.
    #[must_use]
    pub fn kinds(&self) -> Vec<&str> {
        self.contents().map(Content::type_name).collect()
    }
}

/// Options with these tools. The model decides whether it calls one.
#[must_use]
pub fn options(tools: &[Tool]) -> ChatOptions {
    ChatOptions {
        tools: tools.to_vec(),
        tool_choice: Some(ToolChoice::AUTO),
        ..ChatOptions::default()
    }
}

/// Ends a test that hangs.
///
/// # Panics
///
/// The work needs more than 20 seconds.
#[expect(clippy::expect_used, reason = "only tests call this")]
pub async fn in_time<F: IntoFuture>(work: F) -> F::Output {
    let limit = Duration::from_secs(20);
    let result = tokio::time::timeout(limit, work).await;
    result.expect("the work must end in time")
}
