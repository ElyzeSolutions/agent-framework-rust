//! Where a client goes and how it signs in. The chat client and the embedding client share it.

mod builder;
mod settings;

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::usage::FeatureMask;
use agent_framework_transport::{Transport, TransportError, TransportRequest, TransportResponse};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

pub(crate) use builder::{ConnectionOptions, connection_methods};
pub(crate) use settings::named;

/// The name of the provider in traces.
pub const PROVIDER: &str = "gcp.gemini";

const DEVELOPER_URL: &str = "https://generativelanguage.googleapis.com";
const VERTEX_URL: &str = "https://aiplatform.googleapis.com";

/// The letters that a path keeps. A slash is between the parts of the name of a model.
const PATH: AsciiSet = NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~')
    .remove(b'/')
    .remove(b'@')
    .remove(b':');

/// The number of this client in the mask of used features. Python has the same.
const FEATURE: u8 = 59;

/// The connection of one client.
pub(crate) struct Connection {
    pub(crate) transport: Arc<dyn Transport>,
    pub(crate) place: Place,
    /// The address without a slash at the end.
    pub(crate) service_url: String,
    pub(crate) idle_timeout: Option<Duration>,
    version: String,
}

/// The two services with the same models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Place {
    /// The Gemini Developer API.
    Developer,
    /// Vertex AI. With a key alone there is no project.
    Vertex { project: Option<(String, String)> },
}

impl Place {
    pub(crate) fn is_vertex(&self) -> bool {
        matches!(self, Self::Vertex { .. })
    }

    /// The name of a model in a path.
    ///
    /// # Errors
    ///
    /// The name would lead to another path.
    pub(crate) fn model(&self, model: &str) -> Result<String> {
        if model.contains("..") || model.contains(['?', '&']) {
            let text = format!("'{model}' is not the name of a model.");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let starts = |all: &[&str]| all.iter().any(|start| model.starts_with(start));
        let name = match self {
            Self::Developer if starts(&["models/", "tunedModels/"]) => model.to_owned(),
            Self::Developer => format!("models/{model}"),
            Self::Vertex { .. } if starts(&["projects/", "models/", "publishers/"]) => {
                model.to_owned()
            }
            Self::Vertex { .. } => {
                let (publisher, model) = model.split_once('/').unwrap_or(("google", model));
                format!("publishers/{publisher}/models/{model}")
            }
        };
        Ok(name)
    }
}

impl Connection {
    /// Sends a request and waits for the head of the answer.
    pub(crate) async fn send(
        &self,
        request: TransportRequest,
    ) -> Result<TransportResponse, TransportError> {
        FeatureMask::process().mark(FEATURE);
        self.transport.send(request).await
    }

    /// The path of a method of a model, for example `v1/models/gemini-3-pro:generateContent`.
    pub(crate) fn path(&self, model: &str, method: &str) -> Result<String> {
        let model = self.place.model(model)?;
        let model = utf8_percent_encode(&model, &PATH);
        let version = &self.version;
        Ok(match &self.place {
            Place::Vertex {
                project: Some((project, location)),
            } if !model.to_string().starts_with("projects/") => {
                let project = utf8_percent_encode(project, &PATH);
                let location = utf8_percent_encode(location, &PATH);
                format!("{version}/projects/{project}/locations/{location}/{model}:{method}")
            }
            _ => format!("{version}/{model}:{method}"),
        })
    }
}
