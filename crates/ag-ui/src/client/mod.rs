//! The client of an AG-UI server.
//!
//! 1. `request` and `state` make the request from messages and options.
//! 2. `connection` sends it and reads the events.
//! 3. `converter` makes updates of the events, and `join` makes the answer of the updates.

mod builder;
mod connection;
mod converter;
mod join;
mod request;
mod state;

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Error, ErrorKind, JsonMap, Result,
};
use agent_framework_core::{
    ChatClient, ChatOptions, ChatRequest, ChatStream, ClientInfo, Delivery,
};
use agent_framework_transport::CallInfo;
use futures_util::StreamExt as _;
use serde_json::Value;

pub use builder::AgUiChatClientBuilder;
pub use connection::{AgUiConnection, RawEvents};
pub use converter::EventConverter;
pub use join::join_updates;
pub use request::{RunCall, read_interrupts, read_resume};

use crate::ids::new_id;
use crate::json::{first, text_of};
use crate::messages::messages_to_json;
use crate::tools::tools_to_json;
use join::AnswerJoiner;
use state::take_state;

/// The property of a call of a local tool with the conversation at the server.
const THREAD_ID: &str = "agui_thread_id";

/// An AG-UI server as the model of an agent.
///
/// Give it to a `ChatAgent`. The agent keeps the conversation, and it runs its own tools when the agent on the server asks for one.
/// The server only learns their names. Calls of tools of the server come as calls that nobody here runs.
///
/// The client sends exactly the messages that it gets. These options count:
///
/// - `tools`: the server tells its model about them.
/// - `metadata["thread_id"]`: the conversation at the server. Without it, each request has a new one. The answer has the id in
///   `additional_properties["thread_id"]`.
/// - `extra["resume"]`: the answers to the questions of the last run, as [`ResumeEntry`](crate::ResumeEntry). The questions are in
///   `additional_properties["interrupts"]` of the answer.
/// - `extra["available_interrupts"]`: the questions that your program knows, as [`Interrupt`](crate::Interrupt).
/// - `extra["allow_legacy_state_carrier"]`: with `true`, a last message with only a JSON file is a state too.
///
/// State goes into a message with [`state_carrier`](crate::state_carrier).
///
/// ```no_run
/// use agent_framework_ag_ui::AgUiChatClient;
/// use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, types::Message};
///
/// # async fn ask() -> Result<(), agent_framework_core::types::Error> {
/// let client = AgUiChatClient::builder("https://example.com/agent").build()?;
/// let request = ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default());
/// let answer = client.respond(request).finish().await?;
/// assert!(answer.additional_properties.contains_key("thread_id"));
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct AgUiChatClient {
    connection: AgUiConnection,
    info: Arc<ClientInfo>,
}

impl AgUiChatClient {
    /// Starts to make a client for the server at this address.
    pub fn builder(endpoint: impl Into<String>) -> AgUiChatClientBuilder {
        AgUiChatClientBuilder::new(endpoint.into())
    }

    /// A client with this connection.
    #[must_use]
    pub fn new(connection: AgUiConnection) -> Self {
        let info = ClientInfo {
            provider: "agui".into(),
            server_address: connection.server_address().map(str::to_owned),
            ..ClientInfo::default()
        };
        Self {
            connection,
            info: Arc::new(info),
        }
    }

    /// The way to the server.
    #[must_use]
    pub fn connection(&self) -> &AgUiConnection {
        &self.connection
    }
}

impl fmt::Debug for AgUiChatClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("AgUiChatClient")
            .field(&self.connection)
            .finish()
    }
}

impl ChatClient for AgUiChatClient {
    fn info(&self) -> &ClientInfo {
        &self.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let connection = self.connection.clone();
        ChatStream::generate(|out| async move {
            mark_feature_used(features::AG_UI);
            let is_streamed = request.delivery == Delivery::Streamed;
            let call = call_of(&request);
            let run = run_of(&request)?;
            let mut answer = Answer {
                converter: EventConverter::default(),
                joiner: AnswerJoiner::default(),
                own_tools: request
                    .options
                    .tools
                    .iter()
                    .map(|tool| tool.name().to_owned())
                    .collect(),
                thread_id: run.thread_id.clone(),
                own_call: None,
                is_over: false,
            };
            let mut events = connection.post_with(&run, call);
            // The messages can be long, and the answer can take minutes.
            drop((run, request));
            while let Some(event) = events.next().await {
                if let Some(update) = answer.read(&event?)?
                    && is_streamed
                {
                    out.send(update).await;
                }
            }
            answer.finish()
        })
    }
}

/// How far one answer is.
struct Answer {
    converter: EventConverter,
    joiner: AnswerJoiner,
    /// The names of the tools that run here.
    own_tools: BTreeSet<String>,
    thread_id: String,
    /// The id of the framework for the last call of a tool that runs here. Without one, the loop of the agent makes the answer again
    /// from the updates, and notes for an earlier message lose their place.
    own_call: Option<String>,
    /// The run ended after the last part of a call that runs here.
    is_over: bool,
}

impl Answer {
    fn read(&mut self, event: &JsonMap) -> Result<Option<ChatResponseUpdate>> {
        let name = converter::type_of(event).to_ascii_uppercase();
        self.is_over |= name == "RUN_FINISHED" || name == "RUN_ERROR";
        if name == "RUN_ERROR" && self.own_call.is_some() {
            return Err(taken_back(
                "The AG-UI server invalidated partial output containing a local client tool call.",
            ));
        }
        let Some(mut update) = self.converter.convert(event) else {
            return Ok(None);
        };
        for content in &mut update.contents {
            let Some(call) = content.as_function_call_mut() else {
                continue;
            };
            if self.own_tools.contains(&call.name) {
                // An answer can have several runs. The end of an earlier one says nothing about this call.
                self.is_over = false;
                // Each start is another call, also with a `toolCallId` that the server used before.
                if name == "TOOL_CALL_START" || self.own_call.is_none() {
                    self.own_call = Some(format!("af-call-{}", new_id()));
                }
                call.id.clone_from(&self.own_call);
                let thread_id = self.thread_id.clone().into();
                content
                    .additional_properties
                    .insert(THREAD_ID.to_owned(), thread_id);
            } else {
                call.hosted = true;
            }
        }
        self.joiner.push(update.clone())?;
        Ok(Some(update))
    }

    fn finish(self) -> Result<ChatResponse> {
        // A proxy can cut an answer without an error. Then nobody knows whether the arguments are complete.
        if self.own_call.is_some() && !self.is_over {
            return Err(taken_back(
                "The AG-UI server ended partial output containing a local client tool call before the end of the run.",
            ));
        }
        self.joiner.finish()
    }
}

fn taken_back(text: &str) -> Error {
    Error::new(ErrorKind::ResponseInvalidated, text)
}

fn run_of(request: &ChatRequest) -> Result<RunCall> {
    let options = &request.options;
    let mut messages: Vec<_> = request.messages.visible().cloned().collect();
    let allow_unmarked = options.extra.get("allow_legacy_state_carrier");
    let state = take_state(
        &mut messages,
        allow_unmarked.is_some_and(|yes| *yes == true),
    );
    let run_id = format!("run_{}", new_id());
    let mut run = RunCall::new(thread_id(options), run_id, messages_to_json(&messages));
    run.state = state;
    run.tools = tools_to_json(&options.tools);
    let option = |names: &[&str]| {
        let mut values = names.iter().filter_map(|name| options.extra.get(*name));
        values.find(|value| !value.is_null()).cloned()
    };
    let interrupts = option(&["available_interrupts", "availableInterrupts"]);
    run.available_interrupts = interrupts.as_ref().map(read_interrupts).transpose()?;
    run.resume = option(&["resume"]).map(read_resume).transpose()?;
    Ok(run)
}

fn thread_id(options: &ChatOptions) -> String {
    let id: Option<&Value> = first(&options.metadata, &["thread_id"]);
    id.map_or_else(|| format!("thread_{}", new_id()), text_of)
}

fn call_of(request: &ChatRequest) -> CallInfo {
    let call = &request.call;
    let mut info = CallInfo::default();
    info.run_id = Some(Arc::clone(&call.run_id)).filter(|id| !id.is_empty());
    info.call_index = Some(call.index).filter(|index| *index > 0);
    info.deadline = call.deadline;
    info.context = call.values.typed().clone();
    info
}
