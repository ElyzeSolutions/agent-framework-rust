//! Options of a model request.

mod allowed;
mod choice;
mod format;
mod instructions;
mod saved;

use std::collections::BTreeMap;
use std::fmt;

use agent_framework_types::{ContinuationToken, Error, ErrorKind, JsonMap, Result};

pub use allowed::AllowedTools;
pub use choice::{ToolChoice, ToolMode};
#[cfg(feature = "schema")]
pub(crate) use format::DATA;
pub use format::{JsonSchemaFormat, ResponseFormat};
pub use instructions::Instructions;

use crate::Tool;
use crate::values::Names;

/// Options of a model request, of a run or of an agent.
///
/// A field that is `None` or empty says nothing: the value of the agent, of the client or of the service counts.
///
/// ```
/// use agent_framework_core::ChatOptions;
///
/// let options = ChatOptions {
///     temperature: Some(0.2),
///     ..ChatOptions::default()
/// };
/// # assert!(options.validate().is_ok());
/// ```
#[derive(Clone, Default)]
pub struct ChatOptions {
    /// The model.
    pub model: Option<String>,
    /// Instructions for the model. The client puts them where its service wants them.
    pub instructions: Option<Instructions>,
    /// What the model can call.
    pub tools: Vec<Tool>,
    /// Whether the model must call a tool, and which one.
    pub tool_choice: Option<ToolChoice>,
    /// The model may call several tools in one answer.
    pub allow_multiple_tool_calls: Option<bool>,
    /// The form of the answer.
    pub response_format: Option<ResponseFormat>,
    /// How free the choice of words is, 0 to 2.
    pub temperature: Option<f64>,
    /// The share of likely words that count, 0 to 1.
    pub top_p: Option<f64>,
    /// The most tokens of the answer.
    pub max_tokens: Option<u32>,
    /// Texts that end the answer.
    pub stop: Option<Vec<String>>,
    /// The same number gives, as far as the service can, the same answer.
    pub seed: Option<i64>,
    /// Makes tokens more or less likely. The key is the id of the token.
    pub logit_bias: BTreeMap<String, f64>,
    /// Makes words that came often less likely, -2 to 2.
    pub frequency_penalty: Option<f64>,
    /// Makes words that came once less likely, -2 to 2.
    pub presence_penalty: Option<f64>,
    /// Data that the service keeps with the answer.
    pub metadata: JsonMap,
    /// The person, for the service.
    pub user: Option<String>,
    /// The service keeps the answer. `None` is the default of the client.
    pub store: Option<bool>,
    /// Continues a conversation that the service keeps.
    pub conversation_id: Option<String>,
    /// Continues work that is not finished.
    pub continuation_token: Option<ContinuationToken>,
    /// Options of one service. They go into the request as they are.
    pub extra: JsonMap,
    /// JSON of the program. It is never sent.
    pub additional_properties: JsonMap,
}

/// The open options can hold headers with a credential, so only their names are shown.
impl fmt::Debug for ChatOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        macro_rules! show {
            ($($name:ident)*) => {{
                // Without `..`, so that nobody forgets a new field.
                let Self { $($name,)* extra, additional_properties } = self;
                f.debug_struct("ChatOptions")
                    $(.field(stringify!($name), $name))*
                    .field("extra", &Names(extra))
                    .field("additional_properties", &Names(additional_properties))
                    .finish()
            }};
        }
        show! {
            model instructions tools tool_choice allow_multiple_tool_calls response_format temperature top_p max_tokens stop seed
            logit_bias frequency_penalty presence_penalty metadata user store conversation_id continuation_token
        }
    }
}

impl ChatOptions {
    /// Puts other options over these ones.
    ///
    /// Instructions and tools are added after the ones that are here. The maps `logit_bias`, `metadata`, `extra` and
    /// `additional_properties` are joined key by key. Each other value takes the place of the old one. A value that is not set
    /// removes nothing.
    ///
    /// Two different tools with one name both stay. [`join_tools`](crate::join_tools) finds them before the model is called.
    #[must_use]
    pub fn merge(&self, over: &Self) -> Self {
        let mut all = self.clone();
        all.instructions = match (all.instructions.take(), over.instructions.clone()) {
            (Some(base), Some(more)) => Some(base.join(more)),
            (base, more) => base.or(more),
        };
        for tool in &over.tools {
            if !all.tools.iter().any(|known| known.is_same(tool)) {
                all.tools.push(tool.clone());
            }
        }
        all.logit_bias.extend(over.logit_bias.clone());
        for (map, more) in [
            (&mut all.metadata, &over.metadata),
            (&mut all.extra, &over.extra),
            (&mut all.additional_properties, &over.additional_properties),
        ] {
            map.extend(more.clone());
        }
        macro_rules! replace {
            ($($name:ident)*) => { $(if over.$name.is_some() { all.$name.clone_from(&over.$name); })* };
        }
        replace! {
            model tool_choice allow_multiple_tool_calls response_format temperature top_p max_tokens stop seed
            frequency_penalty presence_penalty user store conversation_id continuation_token
        }
        all
    }

    /// Checks the numbers. A client does it before it sends the request.
    ///
    /// # Errors
    ///
    /// A number is outside of its limits.
    pub fn validate(&self) -> Result<()> {
        let penalty = -2.0..=2.0;
        for (name, value, limits) in [
            ("frequency_penalty", self.frequency_penalty, &penalty),
            ("presence_penalty", self.presence_penalty, &penalty),
            ("temperature", self.temperature, &(0.0..=2.0)),
            ("top_p", self.top_p, &(0.0..=1.0)),
        ] {
            if value.is_some_and(|value| !limits.contains(&value)) {
                let (low, high) = (limits.start(), limits.end());
                let text = format!("{name} must be between {low:.1} and {high:.1}");
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
        }
        if self.max_tokens == Some(0) {
            let text = "max_tokens must be greater than 0";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(())
    }
}
