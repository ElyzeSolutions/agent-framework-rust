//! The requests that this crate sends.

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use crate::CompletionRequest;

/// A request for something with a name and arguments.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NamedRequest {
    /// The name that the server uses.
    pub name: String,
    /// The arguments.
    pub arguments: JsonMap,
    /// Data beside the arguments.
    pub meta: Option<JsonMap>,
    /// Answers to the questions of the server in the round before.
    pub answers: Option<Answers>,
}

/// Answers to questions that a server asked in place of a result.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answers {
    /// The answers, by the key of the question.
    pub responses: JsonMap,
    /// What the server wants to have back unchanged.
    pub state: Option<String>,
}

impl Answers {
    fn write_to(&self, params: &mut JsonMap) {
        if !self.responses.is_empty() {
            params.insert("inputResponses".into(), self.responses.clone().into());
        }
        if let Some(state) = &self.state {
            params.insert("requestState".into(), state.as_str().into());
        }
    }
}

impl NamedRequest {
    fn params(&self) -> JsonMap {
        let mut params = JsonMap::new();
        params.insert("name".into(), self.name.as_str().into());
        params.insert("arguments".into(), self.arguments.clone().into());
        if let Some(meta) = &self.meta {
            params.insert("_meta".into(), meta.clone().into());
        }
        if let Some(answers) = &self.answers {
            answers.write_to(&mut params);
        }
        params
    }
}

/// One request to an MCP server.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum McpRequest {
    /// One page of the list of tools.
    ListTools {
        /// The place of the page. An empty text is also a place.
        cursor: Option<String>,
    },
    /// One page of the list of prompts.
    ListPrompts {
        /// The place of the page.
        cursor: Option<String>,
    },
    /// Runs a tool.
    CallTool(NamedRequest),
    /// Fills a prompt. Its arguments are texts.
    GetPrompt(NamedRequest),
    /// Reads a resource.
    ReadResource {
        /// Its address.
        uri: String,
        /// Goes to the server also when the connection keeps an answer that the server called fresh.
        is_fresh: bool,
        /// Answers to the questions of the server in the round before.
        answers: Option<Answers>,
    },
    /// One page of the list of resources.
    ListResources {
        /// The place of the page.
        cursor: Option<String>,
    },
    /// One page of the list of templates for addresses of resources.
    ListResourceTemplates {
        /// The place of the page.
        cursor: Option<String>,
    },
    /// Asks for values that fit what a person typed.
    Complete(CompletionRequest),
    /// One page of the list of skills.
    ListSkills {
        /// The place of the page.
        cursor: Option<String>,
    },
    /// Asks for one skill of the list.
    GetSkill {
        /// The address of its `SKILL.md`.
        uri: String,
    },
    /// Asks whether the server is there.
    Ping,
    /// Chooses which lines of its log the server sends.
    SetLogLevel {
        /// The level of the protocol, for example `warning`.
        level: String,
    },
    /// Asks how far a task is.
    GetTask {
        /// The id of the task.
        id: String,
    },
    /// Answers questions of a task.
    UpdateTask {
        /// The id of the task.
        id: String,
        /// The answers, by the key of the question.
        responses: JsonMap,
    },
    /// Asks the server to end a task.
    CancelTask {
        /// The id of the task.
        id: String,
    },
}

impl McpRequest {
    /// The method of the protocol.
    #[must_use]
    pub const fn method(&self) -> &'static str {
        match self {
            Self::ListTools { .. } => "tools/list",
            Self::ListPrompts { .. } => "prompts/list",
            Self::CallTool(_) => "tools/call",
            Self::GetPrompt(_) => "prompts/get",
            Self::ReadResource { .. } => "resources/read",
            Self::ListResources { .. } => "resources/list",
            Self::ListResourceTemplates { .. } => "resources/templates/list",
            Self::Complete(_) => "completion/complete",
            Self::ListSkills { .. } => "skills/list",
            Self::GetSkill { .. } => "skills/get",
            Self::Ping => "ping",
            Self::SetLogLevel { .. } => "logging/setLevel",
            Self::GetTask { .. } => "tasks/get",
            Self::UpdateTask { .. } => "tasks/update",
            Self::CancelTask { .. } => "tasks/cancel",
        }
    }

    /// The parameters of the protocol.
    #[must_use]
    pub fn params(&self) -> JsonMap {
        let params = match self {
            Self::CallTool(request) | Self::GetPrompt(request) => return request.params(),
            Self::Complete(request) => return request.params(),
            Self::ReadResource { uri, answers, .. } => {
                let mut params = JsonMap::new();
                params.insert("uri".into(), uri.as_str().into());
                if let Some(answers) = answers {
                    answers.write_to(&mut params);
                }
                return params;
            }
            Self::ListTools { cursor }
            | Self::ListPrompts { cursor }
            | Self::ListResources { cursor }
            | Self::ListResourceTemplates { cursor }
            | Self::ListSkills { cursor } => match cursor {
                Some(cursor) => json!({ "cursor": cursor }),
                None => Value::Null,
            },
            Self::GetSkill { uri } => json!({ "uri": uri }),
            Self::Ping => Value::Null,
            Self::SetLogLevel { level } => json!({ "level": level }),
            Self::GetTask { id } | Self::CancelTask { id } => json!({ "taskId": id }),
            Self::UpdateTask { id, responses } => {
                json!({ "taskId": id, "inputResponses": responses })
            }
        };
        match params {
            Value::Object(params) => params,
            _ => JsonMap::new(),
        }
    }
}
