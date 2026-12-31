//! The notebook of one run.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_types::{AgentResponse, JsonMap, Message};
use serde_json::{Value, json};

use crate::middleware::{ChatContext, Middleware, MiddlewareSet, ToolCall, ToolGate};
use crate::{AgentInfo, ChatOptions, Instructions, Session, Tool, Values};

/// The key of the mark that says where a message comes from.
const ATTRIBUTION: &str = "_attribution";

/// The notebook of one run. Providers write into it before the first model call.
///
/// It takes chat and tool middleware only: agent middleware is around the providers, so it would come too late.
#[derive(Default)]
pub struct Turn {
    /// Who runs.
    pub agent: AgentInfo,
    /// The session. A run without a session of the caller has a private one that is lost after the run.
    pub session: Session,
    /// The options of the caller, without the ones of the agent.
    pub options: ChatOptions,
    /// The new messages of the caller.
    pub input: Vec<Message>,
    /// Values of the program.
    pub values: Values,
    /// Instructions of providers, in order. They go after the ones of the agent.
    pub instructions: Vec<Instructions>,
    /// Tools of providers, in order. They go after the ones of the agent.
    pub tools: Vec<Tool>,
    /// Chat and tool middleware of providers. It is inside of the middleware of the agent and of the caller.
    middleware: MiddlewareSet,
    /// Messages of providers, in their order. They go before the input.
    context: Vec<(Arc<str>, Vec<Message>)>,
    /// A provider has several lists, so the order of all messages is fixed.
    has_exact_order: bool,
}

impl Turn {
    /// The messages of the providers so far, each list with the id of its provider. After compaction a provider can have several
    /// lists.
    #[must_use]
    pub fn context(&self) -> &[(Arc<str>, Vec<Message>)] {
        &self.context
    }

    /// Adds messages of the provider with this id. The messages get a mark with the id.
    pub fn add_messages(&mut self, id: &str, messages: impl IntoIterator<Item = Message>) {
        self.add_messages_of(id, &[], messages);
    }

    /// The same as [`add_messages`](Self::add_messages), for messages that were learned in other sessions. The mark names these
    /// sessions too.
    pub fn add_messages_of(
        &mut self,
        id: &str,
        sessions: &[String],
        messages: impl IntoIterator<Item = Message>,
    ) {
        let marked = messages.into_iter().map(|mut message| {
            attribute(&mut message.additional_properties, id, sessions);
            message
        });
        let is_own = |(known, _): &&mut (Arc<str>, Vec<Message>)| **known == *id;
        let list = if self.has_exact_order {
            self.context.last_mut().filter(is_own)
        } else {
            self.context.iter_mut().find(is_own)
        };
        match list {
            Some((_, list)) => list.extend(marked),
            None => self.context.push((id.into(), marked.collect())),
        }
    }

    /// Takes all messages of the providers out, to change them. Give them back with [`set_context`](Self::set_context).
    pub fn take_context(&mut self) -> Vec<(Arc<str>, Vec<Message>)> {
        std::mem::take(&mut self.context)
    }

    /// Sets all messages of the providers, in their exact order. For compaction: it can put a summary between two messages of one
    /// provider, and then this provider has two lists. A message that comes later goes to the end in this case.
    pub fn set_context(&mut self, context: Vec<(Arc<str>, Vec<Message>)>) {
        let mut known = HashSet::new();
        self.has_exact_order = !context.iter().all(|(id, _)| known.insert(id));
        self.context = context;
    }

    /// Adds instructions.
    pub fn add_instructions(&mut self, instructions: impl Into<Instructions>) {
        self.instructions.push(instructions.into());
    }

    /// Adds a tool.
    pub fn add_tool(&mut self, tool: Tool) {
        self.tools.push(tool);
    }

    /// Adds middleware around each model call. It is the innermost one: it sees the complete request, right before compaction.
    pub fn add_chat_middleware(&mut self, middleware: impl Middleware<ChatContext> + 'static) {
        self.middleware.chat.push(Arc::new(middleware));
    }

    /// Adds middleware around each tool call.
    pub fn add_tool_middleware(&mut self, middleware: impl Middleware<ToolCall> + 'static) {
        self.middleware.tool.push(Arc::new(middleware));
    }

    /// Adds a gate: it looks at each new tool call before a person is asked about it.
    pub fn add_tool_gate(&mut self, gate: impl ToolGate + 'static) {
        self.middleware.gates.push(Arc::new(gate));
    }

    /// Takes the middleware of the providers. The agent does it.
    pub fn take_middleware(&mut self) -> MiddlewareSet {
        std::mem::take(&mut self.middleware)
    }

    /// Ends the notebook with the answer of the run. The agent does it.
    #[must_use]
    pub fn finish(self, answer: AgentResponse) -> FinishedTurn {
        FinishedTurn {
            agent: self.agent,
            session: self.session,
            values: self.values,
            context: self.context,
            input: self.input,
            answer,
        }
    }
}

/// A run that ended with success.
#[derive(Debug, Clone)]
pub struct FinishedTurn {
    /// Who ran.
    pub agent: AgentInfo,
    /// The session.
    pub session: Session,
    /// Values of the program.
    pub values: Values,
    /// The messages of the providers, each list with the id of its provider.
    pub context: Vec<(Arc<str>, Vec<Message>)>,
    /// The new messages of the caller.
    pub input: Vec<Message>,
    /// The answer.
    pub answer: AgentResponse,
}

/// Says where a message comes from. A mark that the message has already stays, and gets only what is missing.
fn attribute(properties: &mut JsonMap, id: &str, sessions: &[String]) {
    let mark = properties
        .entry(ATTRIBUTION)
        .or_insert_with(|| Value::Object(JsonMap::new()));
    let Value::Object(mark) = mark else {
        return;
    };
    mark.entry("source_id").or_insert_with(|| json!(id));
    if sessions.is_empty() {
        return;
    }
    let known = mark
        .entry("origin_session_ids")
        .or_insert_with(|| json!([]));
    if let Value::Array(known) = known {
        for session in sessions {
            if !known.iter().any(|known| known.as_str() == Some(session)) {
                known.push(json!(session));
            }
        }
    }
}
