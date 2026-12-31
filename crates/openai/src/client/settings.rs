//! Finds the service, the model and the credentials.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result, ShownUri};
use agent_framework_core::{Settings, exactly_one};
use agent_framework_transport::Transport;
use http::{HeaderMap, HeaderValue};
use serde::Serialize;

use super::builder::{Given, OpenAiChatClientBuilder};
use super::credential::Key;
use super::wire::{Login, Scheme, add_product};

const OPENAI_URL: &str = "https://api.openai.com/v1/";
const DEFAULT_VERSION: &str = "preview";
const ORGANIZATION: &str = "openai-organization";
const PROJECT: &str = "openai-project";

/// The settings that a client found. No key is in them, so a program can log them with `Debug`. As JSON, an address is complete, also with a
/// user or a query that the program gave.
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Service {
    /// The name of the provider for traces: `openai`, `azure.ai.openai`, or the one that the program gave.
    pub provider: &'static str,
    /// The model, when a request names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The organization at OpenAI.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub org_id: Option<String>,
    /// The address of the API, when it was set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// The address of the Azure resource, when it was set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub azure_endpoint: Option<String>,
    /// The version of the API at Azure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_version: Option<String>,
    /// The names of the headers that the program gave. A value can be a secret.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub header_names: Vec<String>,
    /// The address that the client sends to, with a slash at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// An address can have a user or a query, and these can be a secret.
impl fmt::Debug for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Without `..`, so that nobody forgets a new field.
        let Self {
            provider,
            model,
            org_id,
            base_url,
            azure_endpoint,
            api_version,
            header_names,
            url,
        } = self;
        let shown = |url: &Option<String>| format!("{:?}", url.as_deref().map(ShownUri));
        f.debug_struct("Service")
            .field("provider", provider)
            .field("model", model)
            .field("org_id", org_id)
            .field("base_url", &format_args!("{}", shown(base_url)))
            .field("azure_endpoint", &format_args!("{}", shown(azure_endpoint)))
            .field("api_version", api_version)
            .field("header_names", header_names)
            .field("url", &format_args!("{}", shown(url)))
            .finish()
    }
}

/// How requests leave the client.
pub(super) enum Connection {
    /// Through the transport of the program, as it is.
    Given(Arc<dyn Transport>),
    /// To this address, with these credentials and headers.
    Open { address: String, login: Login },
}

pub(super) struct Found {
    pub(super) service: Service,
    pub(super) connection: Connection,
    pub(super) query: Option<String>,
}

pub(super) fn resolve(mut builder: OpenAiChatClientBuilder) -> Result<Found> {
    let file = builder.env_file.take();
    let mut sources = Settings::new("").with_environment(std::mem::take(&mut builder.environment));
    if let Some(file) = file {
        sources = sources.with_env_file(file)?;
    }
    let names = builder.headers.keys();
    let mut names: Vec<_> = names.map(|name| name.as_str().to_owned()).collect();
    names.retain(|name| name != "user-agent");
    names.sort_unstable();
    let is_azure = matches!(builder.given, Some(Given::Azure(..)))
        || builder.azure_endpoint.is_some()
        || builder.credential.is_some();
    let found = if is_azure {
        azure(builder, &sources, false)
    } else if let Some(Given::OpenAi(transport)) = builder.given.take() {
        Ok(Found {
            service: openai_service(&mut builder, &sources),
            connection: Connection::Given(transport),
            query: None,
        })
    } else if let Some(key) = key(&mut builder, &sources, "OPENAI_API_KEY") {
        openai(builder, &sources, key)
    } else {
        azure(builder, &sources, true)
    };
    found.map(|mut found| {
        found.service.header_names = names;
        found
    })
}

fn key(builder: &mut OpenAiChatClientBuilder, sources: &Settings, name: &str) -> Option<Key> {
    let own = builder.key.take();
    own.or_else(|| sources.text(name).map(|key| Key::Text(key.into())))
}

fn openai_service(builder: &mut OpenAiChatClientBuilder, sources: &Settings) -> Service {
    let model = builder.model.take();
    Service {
        provider: "openai",
        model: model.or_else(|| sources.first(&["OPENAI_CHAT_MODEL", "OPENAI_MODEL"])),
        org_id: builder
            .org_id
            .take()
            .or_else(|| sources.text("OPENAI_ORG_ID")),
        base_url: builder
            .base_url
            .take()
            .or_else(|| sources.text("OPENAI_BASE_URL")),
        ..Service::default()
    }
}

fn openai(mut builder: OpenAiChatClientBuilder, sources: &Settings, key: Key) -> Result<Found> {
    let mut service = openai_service(&mut builder, sources);
    if service.model.is_none() {
        return Err(missing(
            "Model must be specified via the 'model' parameter or the 'OPENAI_CHAT_MODEL', 'OPENAI_MODEL' environment variable.",
        ));
    }
    let mut headers = builder.headers;
    add_missing(&mut headers, ORGANIZATION, service.org_id.as_deref())?;
    add_missing(
        &mut headers,
        PROJECT,
        sources.text("OPENAI_PROJECT_ID").as_deref(),
    )?;
    add_product(&mut headers, sources);
    let address = with_slash(service.base_url.as_deref().unwrap_or(OPENAI_URL));
    service.url = Some(address.clone());
    let login = Login {
        headers,
        key,
        scheme: Scheme::Bearer,
    };
    Ok(Found {
        service,
        connection: Connection::Open { address, login },
        query: None,
    })
}

/// `had_no_key`: the client came here because there is no key for OpenAI, and the error must say so.
fn azure(
    mut builder: OpenAiChatClientBuilder,
    sources: &Settings,
    had_no_key: bool,
) -> Result<Found> {
    let endpoint = builder.azure_endpoint.take();
    let endpoint = endpoint.or_else(|| sources.text("AZURE_OPENAI_ENDPOINT"));
    let base_url = builder.base_url.take();
    let base_url = base_url.or_else(|| sources.text("AZURE_OPENAI_BASE_URL"));
    let (transport, deployment) = match builder.given.take() {
        Some(Given::Azure(transport, deployment)) => (Some(transport), deployment),
        Some(Given::OpenAi(transport)) => (Some(transport), None),
        None => (None, None),
    };
    if transport.is_none() {
        check_address(endpoint.as_deref(), base_url.as_deref(), had_no_key)?;
    }
    let model = builder.model.take().or(deployment);
    let model = model
        .or_else(|| sources.first(&["AZURE_OPENAI_CHAT_MODEL", "AZURE_OPENAI_MODEL"]))
        .ok_or_else(|| {
            missing(
                "Azure OpenAI client requires a model, which can be provided via the 'model' parameter, or the \
                 'AZURE_OPENAI_CHAT_MODEL', 'AZURE_OPENAI_MODEL' environment variable.",
            )
        })?;
    let explicit = builder.api_version.take();
    let has_version = explicit.is_some();
    let version = explicit
        .or_else(|| sources.text("AZURE_OPENAI_API_VERSION"))
        .unwrap_or_else(|| DEFAULT_VERSION.to_owned());
    let mut service = Service {
        provider: "azure.ai.openai",
        model: Some(model),
        api_version: Some(version.clone()),
        ..Service::default()
    };
    let query = format!("api-version={}", super::wire::encoded(&version));
    let (connection, query) = if let Some(transport) = transport {
        // A transport can add the version itself, so only a version that the program gave here goes out.
        (Connection::Given(transport), has_version.then_some(query))
    } else {
        let address = match (&base_url, &endpoint) {
            (Some(url), _) => with_slash(url),
            (None, endpoint) => {
                let endpoint = endpoint.as_deref().unwrap_or_default();
                format!("{}/openai/v1/", endpoint.trim_end_matches('/'))
            }
        };
        service.url = Some(address.clone());
        let login = azure_login(builder, sources)?;
        (Connection::Open { address, login }, Some(query))
    };
    service.azure_endpoint = endpoint;
    service.base_url = base_url;
    Ok(Found {
        service,
        connection,
        query,
    })
}

/// A variable for OpenAI never goes to Azure: neither the key nor the organization nor the project.
fn azure_login(mut builder: OpenAiChatClientBuilder, sources: &Settings) -> Result<Login> {
    let (key, scheme) = if let Some(credential) = builder.credential.take() {
        (Key::Provider(credential), Scheme::Bearer)
    } else if let Some(key) = key(&mut builder, sources, "AZURE_OPENAI_API_KEY") {
        (key, Scheme::ApiKey)
    } else {
        return Err(missing(
            "Azure OpenAI client requires either an API key or an Azure AD token provider. This can be provided either as a \
             callable api_key or via the credential parameter.",
        ));
    };
    let mut headers = builder.headers;
    add_product(&mut headers, sources);
    Ok(Login {
        headers,
        key,
        scheme,
    })
}

fn check_address(endpoint: Option<&str>, base_url: Option<&str>, had_no_key: bool) -> Result<()> {
    match (endpoint, base_url) {
        (None, None) if had_no_key => Err(missing(
            "OpenAI credentials are required. Provide the 'api_key' parameter or set 'OPENAI_API_KEY'. To use Azure OpenAI \
             instead, pass 'azure_endpoint' or set 'AZURE_OPENAI_ENDPOINT' or 'AZURE_OPENAI_BASE_URL'.",
        )),
        _ => {
            let both = [
                ("base_url", base_url.is_some()),
                ("endpoint", endpoint.is_some()),
            ];
            exactly_one(&both).map(|_| ())
        }
    }
}

fn add_missing(headers: &mut HeaderMap, name: &'static str, value: Option<&str>) -> Result<()> {
    let Some(value) = value.filter(|_| !headers.contains_key(name)) else {
        return Ok(());
    };
    let value = HeaderValue::from_str(value).map_err(|error| {
        let text =
            format!("The value for the header '{name}' has a letter that a header cannot have.");
        Error::new(ErrorKind::InvalidValue, text).with_source(error)
    })?;
    headers.insert(name, value);
    Ok(())
}

fn with_slash(address: &str) -> String {
    format!("{}/", address.trim_end_matches('/'))
}

fn missing(text: &str) -> Error {
    Error::new(ErrorKind::SettingNotFound, text)
}
