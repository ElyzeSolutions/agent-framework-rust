//! Makes the parts of a message ready for the service. Each part that can hold data of a person must get there.

use agent_framework_core::types::{Content, ContentKind, Message, Result};
use base64::Engine as _;
use base64::alphabet::{STANDARD, URL_SAFE};
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use percent_encoding::percent_decode_str;
use serde::Serialize;

use crate::PurviewFailure;
use crate::model::PurviewContent;

/// A model can be more generous than the rule of base64, so a small mistake must not hide the bytes from the check.
const GENEROUS: GeneralPurposeConfig = GeneralPurposeConfig::new()
    .with_decode_padding_mode(DecodePaddingMode::Indifferent)
    .with_decode_allow_trailing_bits(true);
const BASE64: GeneralPurpose = GeneralPurpose::new(&STANDARD, GENEROUS);
const BASE64_URL: GeneralPurpose = GeneralPurpose::new(&URL_SAFE, GENEROUS);

/// All contents of a message that the service must see.
pub(super) fn contents(message: &Message) -> Result<Vec<PurviewContent>> {
    let mut all = Vec::new();
    for content in &message.contents {
        match &content.kind {
            // Only numbers of tokens.
            ContentKind::Usage(_) => {}
            ContentKind::Text(text) => add_text(&mut all, content, &text.text)?,
            ContentKind::Reasoning(text) => {
                add_text(&mut all, content, text.text.as_deref().unwrap_or_default())?;
            }
            ContentKind::Data(file) => {
                match bytes(&file.uri) {
                    Some(data) if data.is_empty() => {}
                    Some(data) => all.push(PurviewContent::binary(data)),
                    None if file.uri.is_empty() => {}
                    None => all.push(json(content)?),
                }
                all.extend(
                    file.name
                        .iter()
                        .filter(|name| !name.is_empty())
                        .map(PurviewContent::text),
                );
            }
            // Also a kind that comes later: the complete content, because each field can hold data of a person.
            _ => all.push(json(content)?),
        }
    }
    Ok(all)
}

/// The service does not take an empty text. The notes are not a part of the text, so each one goes alone.
fn add_text(all: &mut Vec<PurviewContent>, content: &Content, text: &str) -> Result<()> {
    if !text.is_empty() {
        all.push(PurviewContent::text(text));
    }
    for note in content.annotations.iter().flatten() {
        all.push(json(note)?);
    }
    Ok(())
}

fn json(value: &impl Serialize) -> Result<PurviewContent> {
    let json = serde_json::to_string(value).map_err(|error| {
        let text = "A content has no JSON form, so Purview cannot check it.";
        PurviewFailure::Request.error(text).with_source(error)
    })?;
    Ok(PurviewContent::text(json))
}

/// The bytes of a `data:` address with base64.
fn bytes(uri: &str) -> Option<Vec<u8>> {
    let (scheme, rest) = uri.split_once(':')?;
    let (head, data) = rest.split_once(',')?;
    let (_, coding) = head.rsplit_once(';')?;
    if !scheme.eq_ignore_ascii_case("data") || !coding.trim().eq_ignore_ascii_case("base64") {
        return None;
    }
    let mut data: Vec<u8> = percent_decode_str(data).collect();
    data.retain(|byte| !byte.is_ascii_whitespace());
    let decoded = BASE64.decode(&data);
    decoded.or_else(|_| BASE64_URL.decode(&data)).ok()
}
