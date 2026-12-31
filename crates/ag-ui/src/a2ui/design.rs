//! Lets a model design one surface: ask, check, and ask again with the mistakes.

use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content, Error, ErrorKind, JsonMap,
    Message, Result, Role,
};
use agent_framework_core::{
    ChatOptions, ChatRequest, Delivery, Emitter, ModelCallInfo, Tool, ToolChoice, ToolContext,
};
use futures_util::StreamExt as _;
use serde_json::{Value, json};

use super::catalog::Catalog;
use super::settings::RENDER;
use super::{A2ui, A2uiAttempt, A2uiProblem, check, prompt};
use crate::json::written;

/// The result of the call that brought the surface. The surface itself was in the arguments.
const RENDERED: &str = r#"{"status": "rendered"}"#;

/// The work for one surface.
pub(super) struct Design<'a> {
    pub(super) settings: &'a A2ui,
    pub(super) prompt: String,
    pub(super) conversation: Vec<Message>,
    pub(super) catalog: Option<Catalog>,
    pub(super) out: &'a Emitter<AgentResponseUpdate>,
    pub(super) delivery: Delivery,
    pub(super) context: &'a ToolContext,
}

/// The components and the data of a surface that passed the check.
pub(super) struct Designed {
    pub(super) id: Option<String>,
    pub(super) components: Vec<Value>,
    pub(super) data: JsonMap,
}

impl Designed {
    /// Reads the arguments of the model. It can write anything there.
    fn read(mut arguments: JsonMap) -> Self {
        let id = match arguments.remove("surfaceId") {
            Some(Value::String(id)) if !id.is_empty() => Some(id),
            _ => None,
        };
        let components = match arguments.remove("components") {
            Some(Value::Array(components)) => components,
            _ => Vec::new(),
        };
        let data = match arguments.remove("data") {
            Some(Value::Object(data)) => data,
            _ => JsonMap::new(),
        };
        Self {
            id,
            components,
            data,
        }
    }
}

impl Design<'_> {
    /// Gives the surface, or the text of a tool result that tells why there is none.
    ///
    /// # Errors
    ///
    /// Somebody stopped the run, or the program has a mistake. Another try would not help.
    pub(super) async fn run(self) -> Result<std::result::Result<Designed, String>> {
        let mut attempts = Vec::new();
        let mut problems = Vec::new();
        for number in 1..=self.settings.attempts {
            if let Some(reason) = self.context.stop.reason() {
                return Err(Error::new(ErrorKind::Cancelled, reason.as_str()));
            }
            let prompt = prompt::with_problems(&self.prompt, &problems);
            let designed = match self.ask(prompt).await {
                Ok(arguments) => {
                    let has_call = arguments.is_some();
                    let designed = Designed::read(arguments.unwrap_or_default());
                    problems =
                        check::check(&designed.components, &designed.data, self.catalog.as_ref());
                    if !has_call {
                        let text = "Sub-agent did not call render_a2ui";
                        problems = vec![A2uiProblem::new("empty_components", "components", text)];
                    }
                    Some(designed)
                }
                Err(error) if is_final(&error) => return Err(error),
                Err(error) => {
                    // The text of a provider can have private data, and the model and the client read the result.
                    tracing::warn!(number, kind = ?error.kind(), "the model for an A2UI surface failed");
                    let text = "The model for the surface failed";
                    problems = vec![A2uiProblem::new("subagent_error", RENDER, text)];
                    None
                }
            };
            let attempt = A2uiAttempt {
                number,
                is_right: problems.is_empty(),
                problems: problems.clone(),
            };
            self.settings.tell(&attempt);
            attempts.push(attempt);
            if let (Some(designed), true) = (designed, problems.is_empty()) {
                return Ok(Ok(designed));
            }
        }
        let limit = self.settings.attempts;
        Ok(Err(written(&json!({
            "error": format!("Failed to generate valid A2UI after {limit} attempt(s)"),
            "code": "a2ui_recovery_exhausted",
            "attempts": serde_json::to_value(attempts).unwrap_or_default(),
        }))))
    }

    /// Asks the model one time. The client sees the arguments while they arrive. The answer is `None` without a usable call.
    async fn ask(&self, prompt: String) -> Result<Option<JsonMap>> {
        let mut open_call = None;
        let answer = self.read(prompt, &mut open_call).await;
        if let Ok(answer) = &answer
            && let Some(call) = render_call(answer)
        {
            open_call = Some(call.0.to_owned());
        }
        // A call without a result is a mistake in the conversation, also when the model died in the middle.
        if let Some(call_id) = open_call {
            let result = Content::function_result(call_id, RENDERED);
            let update = AgentResponseUpdate {
                role: Some(Role::TOOL),
                ..AgentResponseUpdate::new(vec![result])
            };
            self.out.send(update).await;
        }
        Ok(render_call(&answer?).and_then(|(_, arguments)| arguments))
    }

    async fn read(&self, prompt: String, open_call: &mut Option<String>) -> Result<ChatResponse> {
        let mut stream = self.settings.designer.respond(self.request(prompt));
        let mut has_updates = false;
        while let Some(update) = stream.next().await {
            let update = update?;
            has_updates = true;
            if open_call.is_none() {
                *open_call = first_call(&update.contents);
            }
            self.out.send(shown(update)).await;
        }
        let answer = stream.finish().await?;
        if !has_updates {
            for message in &answer.messages {
                let update = AgentResponseUpdate {
                    role: Some(message.role.clone()),
                    message_id: message.message_id.clone(),
                    ..AgentResponseUpdate::new(message.contents.clone())
                };
                self.out.send(update).await;
            }
        }
        Ok(answer)
    }

    fn request(&self, prompt: String) -> ChatRequest {
        let mut messages = vec![Message::system(prompt)];
        messages.extend(self.conversation.iter().cloned());
        let options = ChatOptions {
            tools: vec![render_tool()],
            tool_choice: Some(ToolChoice::function(RENDER)),
            ..ChatOptions::default()
        };
        ChatRequest {
            call: ModelCallInfo {
                run_id: Arc::clone(&self.context.run_id),
                deadline: self.context.deadline,
                values: self.context.values.clone(),
                stop: self.context.stop.clone(),
                ..ModelCallInfo::default()
            },
            delivery: self.delivery,
            ..ChatRequest::new(messages, options)
        }
    }
}

/// The part of an update that belongs on the screen. The ids and the raw value of this other conversation stay here: a reader could
/// take them for the ones of the agent.
fn shown(update: ChatResponseUpdate) -> AgentResponseUpdate {
    AgentResponseUpdate {
        role: update.role,
        message_id: update.message_id,
        ..AgentResponseUpdate::new(update.contents)
    }
}

/// A stop, or a mistake of the program. All other errors can be over at the next try.
fn is_final(error: &Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::Cancelled
            | ErrorKind::MiddlewareFailure
            | ErrorKind::Middleware
            | ErrorKind::InvalidType
            | ErrorKind::SettingNotFound
            | ErrorKind::Unsupported
    )
}

fn first_call(contents: &[Content]) -> Option<String> {
    let mut calls = contents.iter().filter_map(Content::as_function_call);
    let call = calls.find(|call| call.name == RENDER && !call.call_id.is_empty())?;
    Some(call.call_id.clone())
}

/// The id and the arguments of the call that brings the surface. Arguments that are no JSON object count as none.
fn render_call(answer: &ChatResponse) -> Option<(&str, Option<JsonMap>)> {
    let contents = answer.messages.iter().flat_map(|message| &message.contents);
    let mut calls = contents.filter_map(Content::as_function_call);
    let call = calls.find(|call| call.name == RENDER)?;
    let arguments = match &call.arguments {
        Some(agent_framework_core::types::Arguments::Map(map)) => Some(map.clone()),
        Some(agent_framework_core::types::Arguments::Text(text)) => serde_json::from_str(text).ok(),
        None => None,
    };
    Some((&call.call_id, arguments))
}

fn render_tool() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "surfaceId": {"type": "string", "description": "Unique surface identifier."},
            "components": {
                "type": "array",
                "description": "A2UI v0.9 component array (flat format). The root component must have id 'root'.",
                "items": {"type": "object"},
            },
            "data": {
                "type": "object",
                "description": "Optional initial data model for the surface (form values, list items for data-bound components, etc.).",
            },
        },
        "required": ["surfaceId", "components"],
    });
    let description = "Render a dynamic A2UI v0.9 surface. The root component must have id 'root'. Use components from the available catalog only.";
    Tool::declaration(RENDER, description, schema)
}
