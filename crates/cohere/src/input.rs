//! Texts and images in the form of Cohere.

use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::{Content, ContentKind, Error, ErrorKind, Result};
use serde::Serialize;
use serde_json::Value;

/// The body of a request.
#[derive(Serialize)]
pub(crate) struct Request<'a> {
    pub(crate) model: &'a str,
    pub(crate) inputs: &'a [Input<'a>],
    #[serde(flatten)]
    pub(crate) wishes: &'a Wishes<'a>,
}

/// What is the same for all requests of one call.
#[derive(Serialize)]
pub(crate) struct Wishes<'a> {
    input_type: &'a Value,
    embedding_types: [&'static str; 1],
    #[serde(skip_serializing_if = "Option::is_none")]
    output_dimension: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    truncate: Option<&'a Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<&'a Value>,
}

impl<'a> Wishes<'a> {
    pub(crate) fn new(options: &'a EmbeddingOptions, default_type: &'a Value) -> Self {
        let more = |name: &str| {
            let value = options.additional_properties.get(name);
            value.filter(|value| !(value.is_null() || value.as_str() == Some("")))
        };
        Self {
            input_type: more("input_type").unwrap_or(default_type),
            embedding_types: ["float"],
            output_dimension: options.dimensions,
            truncate: more("truncate"),
            max_tokens: more("max_tokens"),
        }
    }
}

/// One input. It gives one vector, whatever is in it.
#[derive(Serialize)]
pub(crate) struct Input<'a> {
    content: Vec<Part<'a>>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Part<'a> {
    Text { text: &'a str },
    ImageUrl { image_url: Address<'a> },
}

#[derive(Serialize)]
struct Address<'a> {
    url: &'a str,
}

/// Writes one input. `index` is its place in the list, for the text of an error.
pub(crate) fn input(contents: &[Content], index: usize) -> Result<Input<'_>> {
    if contents.is_empty() {
        let text = format!("The combined input at index {index} has no parts.");
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    let parts = contents.iter().map(|content| part(content, index));
    Ok(Input {
        content: parts.collect::<Result<_>>()?,
    })
}

fn part(content: &Content, index: usize) -> Result<Part<'_>> {
    let wrong = |text: String| Err(Error::new(ErrorKind::InvalidValue, text));
    match &content.kind {
        ContentKind::Text(body) => Ok(Part::Text { text: &body.text }),
        ContentKind::Data(media) | ContentKind::Uri(media)
            if media.media_type.is_some() && content.has_top_level_media_type("image")? =>
        {
            if matches!(content.base64_data(), Ok(Some(_))) {
                let image_url = Address { url: &media.uri };
                return Ok(Part::ImageUrl { image_url });
            }
            wrong(format!(
                "Image Content at index {index} must be a base64 data URI. Use Content::data() to embed image bytes."
            ))
        }
        _ => wrong(format!(
            "Unsupported Content type '{}' with media_type '{}' at index {index}. Expected text content or image content \
             (media_type starting with 'image/').",
            content.type_name(),
            content.media_type().unwrap_or("none"),
        )),
    }
}
