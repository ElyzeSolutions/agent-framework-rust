//! One file of a skill, from the answer to `resources/read`.

use std::sync::Arc;

use agent_framework_core::types::{Content, JsonMap, Result};
use agent_framework_core::{BoxFuture, ToolContext, ToolError};
use agent_framework_skills::SkillResource;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use super::wrong;
use crate::McpServer;
use crate::result::{label_of, size_within};
use crate::skills::guarded;

/// A file that was checked. A copy is cheap.
#[derive(Clone)]
pub(super) struct Document {
    body: Body,
    /// The security label of the server.
    label: Option<Value>,
}

#[derive(Clone)]
enum Body {
    Text(Arc<str>),
    Bytes(Arc<Blob>),
}

struct Blob {
    bytes: Vec<u8>,
    media_type: Option<String>,
    /// Data of the server beside the bytes.
    meta: Option<Value>,
}

impl Document {
    /// Reads the only part of the answer.
    pub(super) fn read(uri: &str, answer: &JsonMap, max_bytes: usize) -> Result<Self> {
        let body = Body::read(uri, answer, max_bytes)?;
        let label = label_of(answer);
        Ok(Self { body, label })
    }

    pub(super) fn as_bytes(&self) -> &[u8] {
        match &self.body {
            Body::Text(text) => text.as_bytes(),
            Body::Bytes(blob) => &blob.bytes,
        }
    }

    /// All bytes that a copy in the cache needs, also what the server sent beside the file.
    pub(super) fn weight(&self) -> usize {
        let meta = match &self.body {
            Body::Text(_) => None,
            Body::Bytes(blob) => blob.meta.as_ref(),
        };
        let beside = [meta, self.label.as_ref()].into_iter().flatten();
        let beside = beside.filter_map(|json| size_within(json, usize::MAX));
        beside.fold(self.as_bytes().len(), usize::saturating_add)
    }

    pub(super) fn text(&self) -> Option<&Arc<str>> {
        match &self.body {
            Body::Text(text) => Some(text),
            Body::Bytes(_) => None,
        }
    }

    pub(super) const fn label(&self) -> Option<&Value> {
        self.label.as_ref()
    }
}

impl Body {
    fn read(uri: &str, answer: &JsonMap, max_bytes: usize) -> Result<Self> {
        let parts = answer.get("contents").and_then(Value::as_array);
        let part = match parts.map_or(&[][..], Vec::as_slice) {
            [part] => part,
            [] => {
                return Err(wrong(format!(
                    "The MCP server returned no content for resource '{uri}'."
                )));
            }
            parts => {
                return Err(wrong(format!(
                    "Resource '{uri}' must contain exactly one text or binary content block; the MCP server returned {}.",
                    parts.len()
                )));
            }
        };
        let check_size = |bytes: usize| {
            if bytes > max_bytes {
                return Err(too_large(uri, max_bytes));
            }
            Ok(())
        };
        if let Some(text) = part.get("text").and_then(Value::as_str) {
            check_size(text.len())?;
            return Ok(Self::Text(text.into()));
        }
        let Some(blob) = part.get("blob").and_then(Value::as_str) else {
            return Err(wrong(format!(
                "The MCP server returned unsupported content for resource '{uri}'."
            )));
        };
        let is_blank = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\r' | b'\n');
        let digits: Vec<u8> = blob.bytes().filter(|byte| !is_blank(byte)).collect();
        // Up to two of the last three bytes can be missing. The exact check comes after the decoding.
        check_size((digits.len() / 4 * 3).saturating_sub(2))?;
        let bytes = STANDARD.decode(digits).map_err(|error| {
            let text = format!("Resource '{uri}' contains invalid base64 content.");
            wrong(text).with_source(error)
        })?;
        check_size(bytes.len())?;
        let media_type = part.get("mimeType").and_then(Value::as_str);
        let media_type = media_type.filter(|name| name.len() <= MAX_MEDIA_TYPE);
        let is_small =
            |meta: &&Value| meta.is_object() && size_within(meta, MAX_META_BYTES).is_some();
        Ok(Self::Bytes(Arc::new(Blob {
            bytes,
            media_type: media_type.map(str::to_owned),
            meta: part.get("_meta").filter(is_small).cloned(),
        })))
    }

    fn contents(&self) -> Vec<Content> {
        match self {
            Self::Text(text) if text.is_empty() => Vec::new(),
            Self::Text(text) => vec![Content::text(text.as_ref())],
            Self::Bytes(blob) => {
                let media_type = blob.media_type.as_deref();
                let media_type = media_type.unwrap_or("application/octet-stream");
                let mut content = Content::data(&blob.bytes, media_type);
                if let Some(meta) = &blob.meta {
                    let properties = &mut content.additional_properties;
                    properties.insert("_meta".into(), meta.clone());
                }
                vec![content]
            }
        }
    }
}

/// The most bytes that a file keeps beside its own ones. The limits of a skill count only the bytes of its files.
const MAX_META_BYTES: usize = 64 * 1024;
/// The most letters of a media type.
const MAX_MEDIA_TYPE: usize = 255;

pub(super) fn too_large(uri: &str, max_bytes: usize) -> agent_framework_core::types::Error {
    wrong(format!(
        "Resource '{uri}' exceeds the maximum allowed size ({max_bytes} bytes)."
    ))
}

/// A document under the name that the model used.
pub(super) struct Named {
    pub(super) name: String,
    pub(super) document: Document,
    pub(super) server: McpServer,
}

impl SkillResource for Named {
    fn name(&self) -> &str {
        &self.name
    }

    fn read(&self, context: ToolContext) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        let Document { body, label } = &self.document;
        let contents = guarded(
            &self.server,
            label.as_ref(),
            Some(&context),
            body.contents(),
        );
        Box::pin(std::future::ready(contents.map_err(ToolError::from)))
    }
}
