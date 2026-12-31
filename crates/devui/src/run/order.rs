//! What a request wants.

use agent_framework_core::types::JsonMap;
use http::StatusCode;
use serde_json::Value;

use crate::json::Json as _;
use crate::refusal::{Answer, Refusal};

/// A request for a run: the body of `POST /v1/responses`, with the parts that a run uses.
#[derive(Clone, Default)]
pub struct RunOrder {
    /// The agent or the workflow, from `metadata.entity_id`.
    pub entity_id: Option<String>,
    /// The model of the request. The response has it again; the run does not use it.
    pub model: Option<String>,
    /// What the person says.
    pub input: Value,
    /// The caller reads the events and not only the end.
    pub stream: bool,
    /// The id of the conversation.
    pub conversation: Option<String>,
    /// The workflow goes on from this checkpoint.
    pub checkpoint_id: Option<String>,
    /// JSON values for the tools of the agent, from `function_invocation_kwargs`.
    pub values: JsonMap,
}

/// The input is private, so only the other parts are shown.
impl std::fmt::Debug for RunOrder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunOrder")
            .field("entity_id", &self.entity_id)
            .field("stream", &self.stream)
            .field("conversation", &self.conversation)
            .finish_non_exhaustive()
    }
}

impl RunOrder {
    /// A run of this entity with this input.
    pub fn new(entity_id: impl Into<String>, input: impl Into<Value>) -> Self {
        Self {
            entity_id: Some(entity_id.into()),
            input: input.into(),
            ..Self::default()
        }
    }

    /// Reads the body of a request.
    ///
    /// # Errors
    ///
    /// The body is no object, or it has no input.
    pub fn from_json(mut body: Value) -> Answer<Self> {
        let wrong = |text: &str| Refusal::detail(StatusCode::UNPROCESSABLE_ENTITY, text);
        let Some(input @ (Value::String(_) | Value::Array(_) | Value::Object(_))) =
            body.get_mut("input").map(Value::take)
        else {
            let text = "The request needs an 'input': a text, a list or an object.";
            return Err(wrong(text));
        };
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let extra = body.at("extra_body");
        // The value beside the other fields of the request counts before the one in `extra_body`.
        let name = "function_invocation_kwargs";
        let values = body
            .at(name)
            .as_object()
            .or_else(|| extra.at(name).as_object());
        let conversation = body.at("conversation");
        Ok(Self {
            entity_id: text(body.at("metadata").at("entity_id")),
            model: text(body.at("model")),
            stream: body.at("stream").as_bool().unwrap_or(false),
            conversation: text(conversation).or_else(|| text(conversation.at("id"))),
            checkpoint_id: text(extra.at("checkpoint_id")),
            values: values.cloned().unwrap_or_default(),
            input,
        })
    }
}
