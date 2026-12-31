//! The model of an agent and its options.

use agent_framework_core::types::Result;

use super::reader::{Part, Source};
use super::{ConnectionDefinition, from_value, show_only};
use crate::value::Record;

/// The model of an agent.
#[derive(Clone, PartialEq, Default)]
pub struct ModelDefinition {
    /// The name of the model.
    pub id: Option<String>,
    /// The provider, for example `OpenAI`. With `api_type` it names a client of the program.
    pub provider: Option<String>,
    /// The interface of the provider, for example `Responses`.
    pub api_type: Option<String>,
    /// How to reach the provider.
    pub connection: Option<ConnectionDefinition>,
    /// The options of the model.
    pub options: Option<ModelOptions>,
}

/// The options of a model.
#[derive(Clone, PartialEq, Default)]
pub struct ModelOptions {
    /// Makes words that came often less likely.
    pub frequency_penalty: Option<f64>,
    /// The most tokens of the answer.
    pub max_output_tokens: Option<u32>,
    /// Makes words that came once less likely.
    pub presence_penalty: Option<f64>,
    /// The same number gives the same answer, as far as the service can.
    pub seed: Option<i64>,
    /// How free the choice of words is.
    pub temperature: Option<f64>,
    /// The number of likely words that count. No client sends it.
    pub top_k: Option<i64>,
    /// The share of likely words that count.
    pub top_p: Option<f64>,
    /// Texts that end the answer.
    pub stop_sequences: Vec<String>,
    /// The model may call several tools in one answer.
    pub allow_multiple_tool_calls: Option<bool>,
    /// All other options, by the name that the author wrote.
    pub additional: Record,
}

show_only!(ModelDefinition: id provider api_type);
show_only!(ModelOptions: temperature top_p max_output_tokens);
from_value!(ModelDefinition ModelOptions);

impl Part for ModelDefinition {
    fn read(source: Source<'_>) -> Result<Self> {
        let fields = source.fields()?;
        let provider = fields.text("provider")?;
        let publisher = fields.text("publisher")?;
        let model = Self {
            id: fields.text("id")?,
            provider: provider.or(publisher),
            api_type: fields.text("apiType")?,
            connection: fields.part("connection")?,
            options: fields.part("options")?,
        };
        fields.get("kind");
        fields.finish();
        Ok(model)
    }
}

impl Part for ModelOptions {
    fn read(source: Source<'_>) -> Result<Self> {
        let fields = source.fields()?;
        let mut options = Self {
            frequency_penalty: fields.number("frequencyPenalty")?,
            max_output_tokens: fields.whole("maxOutputTokens")?,
            presence_penalty: fields.number("presencePenalty")?,
            seed: fields.whole("seed")?,
            temperature: fields.number("temperature")?,
            top_k: fields.whole("topK")?,
            top_p: fields.number("topP")?,
            stop_sequences: fields.texts("stopSequences")?,
            allow_multiple_tool_calls: fields.boolean("allowMultipleToolCalls")?,
            additional: fields.record("additionalProperties")?.unwrap_or_default(),
        };
        fields.get("kind");
        let rest = fields.rest().map(|(name, value)| (name, value.clone()));
        for (name, value) in rest {
            options.additional.insert(name, value);
        }
        Ok(options)
    }
}
