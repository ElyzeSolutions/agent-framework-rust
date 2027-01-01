//! Decides between the two services and between the ways to sign in.

use std::sync::Arc;

use agent_framework_core::telemetry::UserAgent;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Secret, Settings};
use agent_framework_transport::{BearerToken, TransportError, secret_header};
use http::{HeaderMap, HeaderName, HeaderValue};

use super::builder::ConnectionOptions;
use super::{DEVELOPER_URL, Place, VERTEX_URL};

/// A connection that the client opens itself.
pub(super) struct Found {
    pub(super) place: Place,
    pub(super) address: String,
    pub(super) headers: HeaderMap,
    pub(super) token: Option<Arc<dyn BearerToken>>,
}

/// Reads the settings of the connection.
pub(super) fn find(options: &mut ConnectionOptions, settings: &Settings) -> Result<Found> {
    let key = settings.get::<Secret>("api_key", options.api_key.take())?;
    let enterprise = settings.get("genai_use_enterprise", options.enterprise)?;
    let vertexai = settings.get("genai_use_vertexai", options.vertexai)?;
    let project = named(settings, "cloud_project", options.project.take());
    let location = named(settings, "cloud_location", options.location.take());
    // It becomes a part of the host, and the token goes there.
    let is_region = |text: &str| {
        text.chars()
            .all(|it| it.is_ascii_alphanumeric() || it == '-')
    };
    if location.as_deref().is_some_and(|text| !is_region(text)) {
        return Err(wrong(
            "GOOGLE_CLOUD_LOCATION must have only letters, digits and `-`.",
        ));
    }
    if key
        .as_ref()
        .is_some_and(|key| key.expose().trim().is_empty())
    {
        return Err(wrong("GOOGLE_API_KEY must not be empty when provided."));
    }
    if enterprise
        .zip(vertexai)
        .is_some_and(|(one, other)| one != other)
    {
        return Err(wrong(
            "GOOGLE_GENAI_USE_ENTERPRISE and GOOGLE_GENAI_USE_VERTEXAI cannot disagree.",
        ));
    }
    let mut headers = std::mem::take(&mut options.headers);
    let agent = UserAgent::new(settings);
    agent.name_client(&mut headers);
    if let Some(product) = agent
        .text()
        .and_then(|text| HeaderValue::from_str(text).ok())
    {
        let name = HeaderName::from_static("x-goog-api-client");
        headers.entry(name).or_insert(product);
    }
    let is_vertex = enterprise.or(vertexai).unwrap_or_default();
    if !is_vertex {
        let key = key.ok_or_else(|| {
            wrong(
                "Gemini client requires an API key when Vertex AI is not enabled. Set GOOGLE_API_KEY or pass api_key explicitly.",
            )
        })?;
        add_key(&mut headers, &key)?;
        let address = named(settings, "gemini_base_url", options.base_url.take());
        return Ok(Found {
            place: Place::Developer,
            address: address.unwrap_or_else(|| DEVELOPER_URL.to_owned()),
            headers,
            token: None,
        });
    }
    let credentials = options.credentials.take();
    let (project, token) = match (project, location, credentials, key) {
        (Some(project), Some(location), credentials, _) => {
            let token = match credentials {
                Some(credentials) => credentials,
                None => default_credentials(&options.environment)?,
            };
            (Some((project, location)), Some(token))
        }
        (Some(project), None, Some(credentials), _) => {
            (Some((project, "global".to_owned())), Some(credentials))
        }
        (None, _, Some(_), _) => {
            return Err(wrong(
                "Gemini client requires GOOGLE_CLOUD_PROJECT when it signs in with credentials.",
            ));
        }
        // A key alone belongs to a project already, so half of a place says nothing.
        (_, _, None, Some(key)) => {
            add_key(&mut headers, &key)?;
            (None, None)
        }
        (None, None, None, None) => {
            return Err(wrong(
                "Gemini client requires Vertex AI credentials or configuration when Vertex AI is enabled. Provide GOOGLE_API_KEY \
                 for Vertex AI express mode, pass credentials, or set GOOGLE_CLOUD_PROJECT and GOOGLE_CLOUD_LOCATION.",
            ));
        }
        (_, _, None, None) => {
            return Err(wrong(
                "Gemini client requires both GOOGLE_CLOUD_PROJECT and GOOGLE_CLOUD_LOCATION when Vertex AI is enabled without an \
                 API key.",
            ));
        }
    };
    let address = named(settings, "vertex_base_url", options.base_url.take());
    let location = project.as_ref().map(|(_, location)| location.as_str());
    Ok(Found {
        address: address.unwrap_or_else(|| vertex_address(location)),
        place: Place::Vertex { project },
        headers,
        token,
    })
}

/// The value of the program, or else the one of the settings. An empty text counts as missing.
pub(crate) fn named(settings: &Settings, name: &str, given: Option<String>) -> Option<String> {
    let given = given.filter(|text| !text.is_empty());
    given.or_else(|| settings.text(name))
}

/// Each region of Vertex AI has its own address.
fn vertex_address(location: Option<&str>) -> String {
    match location {
        None | Some("global") => VERTEX_URL.to_owned(),
        Some(area @ ("us" | "eu")) => format!("https://aiplatform.{area}.rep.googleapis.com"),
        Some(region) => format!("https://{region}-aiplatform.googleapis.com"),
    }
}

fn add_key(headers: &mut HeaderMap, key: &Secret) -> Result<()> {
    let value = secret_header(key.expose().trim()).map_err(not_open)?;
    headers.insert(HeaderName::from_static("x-goog-api-key"), value);
    Ok(())
}

#[cfg(feature = "google-auth")]
#[expect(clippy::unnecessary_wraps, reason = "without the feature this fails")]
fn default_credentials(
    environment: &agent_framework_core::Environment,
) -> Result<Arc<dyn BearerToken>> {
    let found = crate::credentials::GoogleCredentials::of(environment.clone());
    Ok(Arc::new(found))
}

#[cfg(not(feature = "google-auth"))]
fn default_credentials(_: &agent_framework_core::Environment) -> Result<Arc<dyn BearerToken>> {
    Err(wrong(
        "The feature `google-auth` is off, so Vertex AI needs an API key or credentials.",
    ))
}

pub(super) fn not_open(error: TransportError) -> Error {
    wrong(&format!("The client cannot connect: {error}")).with_source(error)
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
