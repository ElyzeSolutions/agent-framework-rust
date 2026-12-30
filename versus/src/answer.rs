//! The scripted answers of the model.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

/// One answer of the model to one request.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Answer {
    /// The output items, in the order of the model.
    pub items: Vec<Item>,
    /// The token counts. The default is 10 tokens in and 5 tokens out.
    pub usage: Usage,
    /// The model name in the answer. The default is the name in the request.
    pub model: Option<String>,
    /// The id of a conversation object that the service keeps.
    pub conversation: Option<String>,
    /// The model stopped early for this reason, for example `max_output_tokens`.
    pub incomplete: Option<String>,
    /// The answer ends with the status `failed`.
    pub failed: Option<Failure>,
    /// The stream ends with an `error` event. A request without a stream gets the status 500.
    pub error_event: Option<Failure>,
    /// The server refuses the request.
    pub http_error: Option<HttpError>,
    /// Recorded events and a recorded body, sent as they are.
    pub raw: Option<Raw>,
    /// More headers of the HTTP answer.
    pub headers: BTreeMap<String, String>,
    /// The connection breaks after this number of events. Without a stream it breaks in the body.
    pub break_after_events: Option<usize>,
    /// The server sends this number of events and then waits until the client closes the connection.
    pub hold_after_events: Option<usize>,
    /// The server waits before it answers.
    pub delay_ms: u64,
}

/// One output item of an answer.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Item {
    /// A message with text.
    Text(Pieces),
    /// A message with text and citations.
    CitedText(CitedText),
    /// A message in which the model refuses.
    Refusal(Pieces),
    /// A reasoning item.
    Reasoning(Reasoning),
    /// A call of a function tool.
    Call(Call),
    /// An item of a tool that runs at the provider, in the form of the API.
    Hosted(Map<String, Value>),
}

/// Text as one string, or as the pieces that a stream sends.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Pieces {
    /// One piece.
    One(String),
    /// Several pieces.
    Many(Vec<String>),
}

impl Default for Pieces {
    fn default() -> Self {
        Self::One(String::new())
    }
}

impl Pieces {
    /// The pieces in order.
    #[must_use]
    pub fn parts(&self) -> Vec<&str> {
        match self {
            Self::One(text) => vec![text],
            Self::Many(parts) => parts.iter().map(String::as_str).collect(),
        }
    }

    /// The whole text.
    #[must_use]
    pub fn whole(&self) -> String {
        self.parts().concat()
    }
}

/// Text with citations.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CitedText {
    /// The text.
    pub text: Pieces,
    /// The annotations in the form of the API.
    pub citations: Vec<Value>,
}

/// A reasoning item.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Reasoning {
    /// The summary parts. Each part has its own pieces.
    pub summary: Vec<Pieces>,
    /// The raw reasoning text, which some models show.
    pub text: Option<Pieces>,
    /// The encrypted content. A stream first sends another value in the event that opens the item, as the service does.
    pub encrypted: Option<String>,
}

/// A call of a function tool.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    /// The name of the tool.
    pub name: String,
    /// The arguments.
    #[serde(default)]
    pub arguments: Arguments,
    /// The `call_id`. The default is `call_<answer>_<item>`.
    pub id: Option<String>,
}

/// The arguments of a call.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Arguments {
    /// The exact text, also when it is not valid JSON.
    Text(Pieces),
    /// An object. A stream sends it in two pieces.
    Object(Map<String, Value>),
}

impl Default for Arguments {
    fn default() -> Self {
        Self::Object(Map::new())
    }
}

impl Arguments {
    /// The pieces that a stream sends.
    #[must_use]
    pub fn parts(&self) -> Vec<String> {
        match self {
            Self::Text(pieces) => pieces.parts().into_iter().map(str::to_owned).collect(),
            Self::Object(object) => {
                let text = Value::Object(object.clone()).to_string();
                let middle = text.chars().count() / 2;
                let first: String = text.chars().take(middle).collect();
                let second: String = text.chars().skip(middle).collect();
                vec![first, second]
            }
        }
    }
}

/// The token counts of an answer.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Usage {
    /// Tokens of the request.
    pub input: u64,
    /// Tokens of the request that came from the cache.
    pub cached: u64,
    /// Tokens of the answer.
    pub output: u64,
    /// Tokens of the answer that are reasoning.
    pub reasoning: u64,
}

impl Default for Usage {
    fn default() -> Self {
        Self {
            input: 10,
            cached: 0,
            output: 5,
            reasoning: 0,
        }
    }
}

/// An error that the provider reports inside an answer.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    /// The error code, for example `server_error`.
    pub code: String,
    /// The text of the error.
    pub message: String,
}

/// An HTTP answer that is not a success.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpError {
    /// The HTTP status.
    pub status: u16,
    /// The error code in the body.
    pub code: String,
    /// The text in the body.
    pub message: String,
}

/// A recorded answer.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Raw {
    /// The events of a stream.
    pub events: Vec<Value>,
    /// The body of an answer without a stream.
    pub whole: Option<Value>,
}
