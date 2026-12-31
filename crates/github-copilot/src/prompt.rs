//! What GitHub Copilot gets for the messages of a run.

use agent_framework_core::types::{ContentKind, Message};
use agent_framework_core::{Instructions, Turn};
use copilot_sdk::Attachment;
use serde_json::Value;

/// The instructions of the providers and the texts of all messages.
pub(crate) fn prompt(turn: &Turn, messages: &[&Message]) -> String {
    let instructions = turn.instructions.iter().map(plain);
    let texts = messages.iter().map(|message| message.text());
    instructions.chain(texts).collect::<Vec<_>>().join("\n")
}

fn plain(instructions: &Instructions) -> String {
    match instructions {
        Instructions::Text(text) => text.clone(),
        Instructions::Parts(parts) => {
            let text =
                |part: &Value| Some(part.as_str().or_else(|| part["text"].as_str())?.to_owned());
            parts.iter().filter_map(text).collect::<Vec<_>>().join("\n")
        }
    }
}

/// The messages of the providers, and then the input.
pub(crate) fn messages(turn: &Turn) -> Vec<&Message> {
    let context = turn.context().iter().flat_map(|(_, messages)| messages);
    context.chain(&turn.input).collect()
}

/// The images and documents. GitHub Copilot takes no other address than the content itself.
pub(crate) fn attachments(messages: &[&Message]) -> Option<Vec<Attachment>> {
    let mut attachments = Vec::new();
    for content in messages.iter().flat_map(|message| &message.contents) {
        if !matches!(content.kind, ContentKind::Data(_)) {
            continue;
        }
        let encoded = match content.base64_data() {
            Ok(Some(encoded)) if !encoded.is_empty() => encoded,
            Ok(_) => continue,
            Err(_) => {
                tracing::warn!(
                    "Skipping GitHub Copilot attachment with an unsupported data URI; only base64-encoded 'data:' URIs can be forwarded as attachments."
                );
                continue;
            }
        };
        let Some(media_type) = content.media_type().filter(|name| !name.is_empty()) else {
            tracing::warn!(
                "Dropping GitHub Copilot attachment with no media type; the Copilot SDK requires a MIME type for inline binary content."
            );
            continue;
        };
        attachments.push(Attachment::Blob {
            data: encoded.to_owned(),
            mime_type: media_type.to_owned(),
            display_name: None,
        });
    }
    (!attachments.is_empty()).then_some(attachments)
}
