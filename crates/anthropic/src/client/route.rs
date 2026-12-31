//! Where a request goes at each platform, and what its body looks like there.

use std::borrow::Cow;

use agent_framework_core::types::Result;
use agent_framework_transport::encoded;
use http::{HeaderMap, HeaderValue};
use serde_json::Value;

use crate::request::{MCP_BETA, RequestBody, wrong};
use crate::response::Framing;

/// The paths of a platform.
#[derive(Debug)]
pub(super) enum Route {
    /// The Messages API of Anthropic itself, also at Microsoft Foundry.
    Messages,
    Bedrock,
    Vertex {
        region: String,
        project: String,
    },
}

/// The parts of an HTTP request that depend on the platform.
pub(super) struct Written {
    pub(super) path: String,
    pub(super) headers: HeaderMap,
    pub(super) body: Vec<u8>,
}

impl Route {
    /// The connector for MCP is a beta feature that the other platforms do not have. They refuse a name that they do not know.
    pub(super) fn default_betas(&self) -> Vec<String> {
        match self {
            Self::Messages => vec![MCP_BETA.to_owned()],
            Self::Bedrock | Self::Vertex { .. } => Vec::new(),
        }
    }

    /// How the events of a stream are cut.
    pub(super) fn framing(&self) -> Framing {
        match self {
            Self::Bedrock => Framing::AwsEventStream,
            Self::Messages | Self::Vertex { .. } => Framing::ServerSentEvents,
        }
    }

    pub(super) fn write(
        &self,
        body: &RequestBody,
        streamed: bool,
        version: &str,
    ) -> Result<Written> {
        let mut headers = HeaderMap::new();
        let mut body = Cow::Borrowed(body);
        let path = match self {
            Self::Messages => {
                headers.insert("anthropic-version", header(version)?);
                "v1/messages?beta=true".to_owned()
            }
            Self::Bedrock => {
                let body = body.to_mut();
                let model = encoded(&take_model(body)?);
                let betas: Vec<_> = std::mem::take(&mut body.betas).into_iter().collect();
                set(body, "anthropic_version", version);
                if !betas.is_empty() {
                    set(body, "anthropic_beta", betas);
                }
                let action = if streamed {
                    "invoke-with-response-stream"
                } else {
                    "invoke"
                };
                format!("model/{model}/{action}")
            }
            Self::Vertex { region, project } => {
                let body = body.to_mut();
                let model = encoded(&take_model(body)?);
                set(body, "anthropic_version", version);
                let action = if streamed {
                    "streamRawPredict"
                } else {
                    "rawPredict"
                };
                let (project, region) = (encoded(project), encoded(region));
                format!(
                    "projects/{project}/locations/{region}/publishers/anthropic/models/{model}:{action}"
                )
            }
        };
        // At Bedrock the path says it.
        if streamed && !matches!(self, Self::Bedrock) {
            set(body.to_mut(), "stream", true);
        }
        if !body.betas.is_empty() {
            let names: Vec<_> = body.betas.iter().map(String::as_str).collect();
            headers.insert("anthropic-beta", header(&names.join(","))?);
        }
        Ok(Written {
            path,
            headers,
            body: body.to_bytes()?,
        })
    }
}

/// A version of the program in `extra_body` wins.
fn set(body: &mut RequestBody, key: &str, value: impl Into<Value>) {
    body.fields.entry(key).or_insert_with(|| value.into());
}

/// These platforms want the model in the path.
fn take_model(body: &mut RequestBody) -> Result<String> {
    match body.fields.remove("model") {
        // A name of only dots would mean another folder.
        Some(Value::String(model)) if model.bytes().any(|byte| byte != b'.') => Ok(model),
        _ => Err(wrong("The model cannot be a part of the address.")),
    }
}

fn header(text: &str) -> Result<HeaderValue> {
    let value = HeaderValue::from_str(text);
    value.map_err(|_| wrong("The version or a beta flag has a letter that a header cannot have."))
}
