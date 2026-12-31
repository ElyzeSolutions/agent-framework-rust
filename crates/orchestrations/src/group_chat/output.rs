//! The JSON answer of an agent that leads a group chat.

use agent_framework_core::ResponseFormat;
use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message, Result, Role};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::fences::fence_bodies;

/// What an agent decides that leads a group chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct AgentOrchestrationOutput {
    /// True when the conversation ends.
    #[serde(deserialize_with = "yes_or_no")]
    pub terminate: bool,
    /// Why the agent decides so.
    pub reason: String,
    /// The name of the next speaker, when the conversation goes on.
    #[serde(default)]
    pub next_speaker: Option<String>,
    /// The last message of the conversation, when it ends.
    #[serde(default)]
    pub final_message: Option<String>,
}

impl AgentOrchestrationOutput {
    /// The form of the answer for the model service.
    #[must_use]
    pub fn format() -> ResponseFormat {
        let optional = |description: &str| {
            json!({
                "anyOf": [{"type": "string"}, {"type": "null"}],
                "description": description,
            })
        };
        let schema = json!({
            "type": "object",
            "properties": {
                "terminate": {"type": "boolean"},
                "reason": {"type": "string"},
                "next_speaker": optional("Name of the next participant to speak (if not terminating)"),
                "final_message": optional("Optional final message if terminating"),
            },
            "required": ["terminate", "reason", "next_speaker", "final_message"],
            "additionalProperties": false,
        });
        ResponseFormat::schema("AgentOrchestrationOutput", schema)
    }

    /// Reads the answer of an agent. Some models put the JSON into a code block, or write several objects. Then the last one counts.
    ///
    /// # Errors
    ///
    /// The answer has no JSON of this form.
    pub fn read(answer: &AgentResponse) -> Result<Self> {
        let is_answer = |text: &String| !text.trim().is_empty();
        let messages = answer.messages.iter().rev();
        let from_model = messages.filter(|message| message.role == Role::ASSISTANT);
        let last = from_model.map(Message::text).find(is_answer);
        let all = Some(answer.text()).filter(|all| is_answer(all) && last.as_ref() != Some(all));
        let texts: Vec<&str> = last.iter().chain(&all).map(|text| text.trim()).collect();
        let blocks = texts.iter().filter_map(|text| fence_bodies(text).pop());
        let candidates: Vec<&str> = texts.iter().copied().chain(blocks).collect();
        let mut problem = None;
        for candidate in candidates {
            match last_object(candidate) {
                Ok(output) => return Ok(output),
                // The problem of the last candidate says the most: it is the text of the code block.
                Err(error) => problem = Some(error),
            }
        }
        let text = "Failed to parse agent orchestration output.";
        Err(match problem {
            Some(problem) => {
                let text = format!("{text} {problem}");
                Error::new(ErrorKind::InvalidValue, text).with_source(problem)
            }
            None => Error::new(
                ErrorKind::InvalidValue,
                format!("{text} The answer has no text."),
            ),
        })
    }
}

fn last_object(text: &str) -> serde_json::Result<AgentOrchestrationOutput> {
    let mut last = Value::Null;
    for value in serde_json::Deserializer::from_str(text).into_iter() {
        last = value?;
    }
    serde_json::from_value(last)
}

/// Some models write `"true"` in place of `true`.
fn yes_or_no<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Written {
        Bool(bool),
        Text(String),
    }
    match Written::deserialize(deserializer)? {
        Written::Bool(value) => Ok(value),
        Written::Text(text) if text.eq_ignore_ascii_case("true") => Ok(true),
        Written::Text(text) if text.eq_ignore_ascii_case("false") => Ok(false),
        Written::Text(_) => Err(serde::de::Error::custom("terminate must be true or false")),
    }
}
