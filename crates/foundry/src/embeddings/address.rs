//! Finds the address of the Embeddings API behind an address of Foundry.

use agent_framework_core::types::{Result, ShownUri};
use http::Uri;

use crate::project::wrong;

/// These hosts end with the name of the cloud, so only the start is here.
const RESOURCES: [&str; 3] = [
    ".services.ai.azure.",
    ".openai.azure.",
    ".cognitiveservices.azure.",
];

/// A model with an address of its own. Such an endpoint has another API.
const SERVERLESS: [&str; 2] = [".inference.ai.azure.com", ".models.ai.azure.com"];

struct Parts {
    scheme: String,
    /// The host in small letters, and the port.
    host: String,
    path: String,
}

/// The address of the models of the resource to which this project belongs.
pub(super) fn of_project(endpoint: &str) -> Result<String> {
    parts(endpoint).map(|parts| of_resource(&parts))
}

/// The address for a Foundry Models endpoint. Another host, for example a gateway before a resource, keeps its path.
pub(super) fn of_models(endpoint: &str) -> Result<String> {
    let parts = parts(endpoint)?;
    let name = parts.host.split(':').next().unwrap_or_default();
    if SERVERLESS.iter().any(|end| name.ends_with(end)) {
        return Err(wrong(format!(
            "Serverless endpoint {:?} is not supported by FoundryEmbeddingClient. Use the Foundry resource endpoint \
             (https://<resource>.services.ai.azure.com) instead, or CohereEmbeddingClient of the crate agent-framework-rust-cohere \
             for a serverless deployment of Cohere.",
            ShownUri(endpoint)
        )));
    }
    let path = parts.path.trim_end_matches('/');
    let Parts { scheme, host, .. } = &parts;
    if path.ends_with("/openai/v1") {
        return Ok(format!("{scheme}://{host}{path}/"));
    }
    if RESOURCES.iter().any(|part| name.contains(part)) {
        return Ok(of_resource(&parts));
    }
    let path = path.strip_suffix("/models").unwrap_or(path);
    Ok(format!("{scheme}://{host}{path}/openai/v1/"))
}

fn of_resource(parts: &Parts) -> String {
    let host = parts.host.replacen(".services.ai.", ".openai.", 1);
    format!("{}://{host}/openai/v1/", parts.scheme)
}

fn parts(endpoint: &str) -> Result<Parts> {
    let unusable = || {
        wrong(format!(
            "Invalid Foundry endpoint: {:?}",
            ShownUri(endpoint)
        ))
    };
    let uri: Uri = endpoint.parse().map_err(|_| unusable())?;
    let (Some(scheme), Some(authority)) = (uri.scheme_str(), uri.authority()) else {
        return Err(unusable());
    };
    // A name and a password do not belong here, and they would come back in `service_url`.
    if authority.as_str().contains('@') {
        return Err(unusable());
    }
    Ok(Parts {
        scheme: scheme.to_owned(),
        host: authority.as_str().to_ascii_lowercase(),
        path: uri.path().to_owned(),
    })
}
