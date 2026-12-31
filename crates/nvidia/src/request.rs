//! Texts and options in the form of the service.

use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use serde::Serialize;
use serde_json::Value;

const INPUT_TYPES: [&str; 2] = ["query", "passage"];
const TRUNCATE_MODES: [&str; 3] = ["NONE", "START", "END"];

/// The body of a request.
#[derive(Serialize)]
pub(crate) struct Request<'a> {
    pub(crate) input: &'a [&'a str],
    pub(crate) model: &'a str,
    #[serde(flatten)]
    pub(crate) wishes: &'a Wishes<'a>,
}

/// What is the same for all requests of one call.
#[derive(Serialize)]
pub(crate) struct Wishes<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    dimensions: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    encoding_format: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    input_type: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    truncate: Option<&'a Value>,
}

impl<'a> Wishes<'a> {
    pub(crate) fn new(options: &'a EmbeddingOptions) -> Result<Self> {
        options.check()?;
        let more = |name: &str| {
            let value = options.additional_properties.get(name);
            value.filter(|value| !value.is_null())
        };
        let one_of = |name: &str, what: &str, known: &[&str]| {
            let value = more(name);
            match value {
                Some(value) if !value.as_str().is_some_and(|text| known.contains(&text)) => {
                    let text = format!(
                        "Unsupported NVIDIA embedding {what}: {value}. Use one of {}.",
                        known.join(", ")
                    );
                    Err(Error::new(ErrorKind::InvalidValue, text))
                }
                value => Ok(value),
            }
        };
        let text = |name: &str| more(name).filter(|value| value.as_str() != Some(""));
        Ok(Self {
            dimensions: options.dimensions,
            encoding_format: text("encoding_format"),
            user: text("user"),
            input_type: one_of("input_type", "input_type", &INPUT_TYPES)?,
            truncate: one_of("truncate", "truncate mode", &TRUNCATE_MODES)?,
        })
    }
}

/// The texts of the inputs.
pub(crate) fn texts(inputs: &[Content]) -> Result<Vec<&str>> {
    let text = |(index, input): (usize, &'_ Content)| {
        input.as_text().is_none().then(|| {
            let text = format!(
                "The NVIDIA embedding client takes only texts, not a content of the type '{}' at index {index}.",
                input.type_name()
            );
            Error::new(ErrorKind::InvalidType, text)
        })
    };
    match inputs.iter().enumerate().find_map(text) {
        Some(error) => Err(error),
        None => Ok(inputs.iter().filter_map(Content::as_text).collect()),
    }
}
