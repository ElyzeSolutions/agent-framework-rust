//! Finds the service, the model and the credentials.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result, ShownUri};
use agent_framework_core::{Settings, exactly_one};
use agent_framework_transport::{Transport, encoded, fixed_token};
use http::{HeaderMap, HeaderValue};
use serde::Serialize;

use super::api::Api;
use super::builder::{ClientBuilder, Given};
use super::wire::{Key, Login, Scheme, key_of};

const OPENAI_URL: &str = "https://api.openai.com/v1/";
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

impl Service {
    /// True when the requests go to `OpenAI` itself. Another service with the same API can miss a new field.
    pub(crate) fn is_openai(&self) -> bool {
        let url = self.url.as_deref().and_then(|url| url.parse().ok());
        url.as_ref().and_then(http::Uri::host).is_some_and(|host| {
            let host = host.to_ascii_lowercase();
            // A region has its own address, for example `eu.api.openai.com`.
            host == "api.openai.com" || host.ends_with(".api.openai.com")
        })
    }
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
    pub(super) by_deployment: bool,
}

impl Found {
    /// A service with one address for all models.
    fn new(service: Service, connection: Connection) -> Self {
        Self {
            service,
            connection,
            query: None,
            by_deployment: false,
        }
    }
}

/// What the program gave, without the part that only one API has.
type Builder = ClientBuilder<()>;

pub(super) fn resolve<A>(builder: ClientBuilder<A>, api: &Api) -> Result<(Found, A)> {
    let (mut builder, own) = builder.split();
    let file = builder.env_file.take();
    let mut sources = Settings::new("").with_environment(std::mem::take(&mut builder.environment));
    if let Some(file) = file {
        sources = sources.with_env_file(file)?;
    }
    let names = builder.headers.keys();
    let mut names: Vec<_> = names.map(|name| name.as_str().to_owned()).collect();
    names.retain(|name| name != "user-agent");
    names.sort_unstable();
    let is_azure = !builder.is_other
        && (matches!(builder.given, Some(Given::Azure(..)))
            || builder.azure_endpoint.is_some()
            || builder.credential.is_some());
    let mut found = if is_azure {
        azure(builder, &sources, api, false)?
    } else if let Some(Given::OpenAi(transport)) = builder.given.take() {
        let service = openai_service(&mut builder, &sources, api);
        Found::new(service, Connection::Given(transport))
    } else if builder.is_other {
        other(builder, &sources)?
    } else if let Some(key) = key(&mut builder, &sources, "OPENAI_API_KEY") {
        openai(builder, &sources, api, key)?
    } else {
        azure(builder, &sources, api, true)?
    };
    found.service.header_names = names;
    Ok((found, own))
}

/// Another service with the same API. Only the program says where it is.
fn other(mut builder: Builder, sources: &Settings) -> Result<Found> {
    let address = with_slash(builder.base_url.as_deref().unwrap_or_default());
    let service = Service {
        model: builder.model.take(),
        base_url: builder.base_url.take(),
        url: Some(address.clone()),
        ..Service::default()
    };
    let mut headers = builder.headers;
    add_missing(&mut headers, ORGANIZATION, builder.org_id.as_deref())?;
    let token = builder.credential.take().map(key_of);
    let key = builder.key.take().or(token);
    let login = Login::new(headers, key, Scheme::Bearer, &address, sources);
    Ok(Found::new(service, Connection::Open { address, login }))
}

fn key(builder: &mut Builder, sources: &Settings, name: &str) -> Option<Key> {
    let own = builder.key.take();
    own.or_else(|| sources.text(name).map(|key| fixed_token(&key)))
}

fn openai_service(builder: &mut Builder, sources: &Settings, api: &Api) -> Service {
    let model = builder.model.take();
    // Another service has its own variables. The program reads them.
    if builder.is_other {
        return Service {
            model,
            base_url: builder.base_url.take(),
            ..Service::default()
        };
    }
    Service {
        provider: "openai",
        model: model.or_else(|| sources.first(api.openai_models)),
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

fn openai(mut builder: Builder, sources: &Settings, api: &Api, key: Key) -> Result<Found> {
    let mut service = openai_service(&mut builder, sources, api);
    if service.model.is_none() && !api.openai_models.is_empty() {
        let names = api.openai_models.join("', '");
        return Err(missing(&format!(
            "Model must be specified via the 'model' parameter or the '{names}' environment variable."
        )));
    }
    let mut headers = builder.headers;
    add_missing(&mut headers, ORGANIZATION, service.org_id.as_deref())?;
    add_missing(
        &mut headers,
        PROJECT,
        sources.text("OPENAI_PROJECT_ID").as_deref(),
    )?;
    let address = with_slash(service.base_url.as_deref().unwrap_or(OPENAI_URL));
    service.url = Some(address.clone());
    let login = Login::new(headers, Some(key), Scheme::Bearer, &address, sources);
    Ok(Found::new(service, Connection::Open { address, login }))
}

/// `had_no_key`: the client came here because there is no key for OpenAI, and the error must say so.
fn azure(mut builder: Builder, sources: &Settings, api: &Api, had_no_key: bool) -> Result<Found> {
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
    let model = model.or_else(|| sources.first(api.azure_models));
    if model.is_none() && !api.azure_models.is_empty() {
        let names = api.azure_models.join("', '");
        return Err(missing(&format!(
            "Azure OpenAI client requires a model, which can be provided via the 'model' parameter, or the \
             '{names}' environment variable."
        )));
    }
    let explicit = builder.api_version.take();
    let has_version = explicit.is_some();
    let version = explicit
        .or_else(|| sources.text("AZURE_OPENAI_API_VERSION"))
        .unwrap_or_else(|| api.azure_version.to_owned());
    let mut service = Service {
        provider: "azure.ai.openai",
        model,
        api_version: Some(version.clone()),
        ..Service::default()
    };
    let query = format!("api-version={}", encoded(&version));
    let mut found = if let Some(transport) = transport {
        let mut found = Found::new(service, Connection::Given(transport));
        // A transport can add the version itself, so only a version that the program gave here goes out.
        found.query = has_version.then_some(query);
        found
    } else {
        let place = azure_address(endpoint.as_deref(), base_url.as_deref(), api);
        service.url = Some(place.address.clone());
        let login = azure_login(builder, sources, &place)?;
        let address = place.address;
        let mut found = Found::new(service, Connection::Open { address, login });
        found.query = (!place.is_openai).then_some(query);
        found.by_deployment = place.by_deployment;
        found
    };
    found.service.azure_endpoint = endpoint;
    found.service.base_url = base_url;
    Ok(found)
}

/// An address at Azure and how to use it.
struct AzureAddress {
    address: String,
    /// The path must name the deployment.
    by_deployment: bool,
    /// It works like the address of `OpenAI`: no version, and each key is a bearer token.
    is_openai: bool,
}

fn azure_address(endpoint: Option<&str>, base_url: Option<&str>, api: &Api) -> AzureAddress {
    let address = match (base_url, endpoint.unwrap_or_default()) {
        (Some(url), _) => with_slash(url),
        (None, endpoint) => {
            let api = if api.by_deployment {
                "openai"
            } else {
                "openai/v1"
            };
            format!("{}/{api}/", endpoint.trim_end_matches('/'))
        }
    };
    let is_openai = api.by_deployment && base_url.is_some() && address.ends_with("/openai/v1/");
    AzureAddress {
        by_deployment: api.by_deployment && !is_openai && !address.contains("/deployments"),
        is_openai,
        address,
    }
}

/// A variable for OpenAI never goes to Azure: neither the key nor the organization nor the project.
fn azure_login(mut builder: Builder, sources: &Settings, place: &AzureAddress) -> Result<Login> {
    let (key, scheme) = if let Some(credential) = builder.credential.take() {
        (key_of(credential), Scheme::Bearer)
    } else if let Some(key) = key(&mut builder, sources, "AZURE_OPENAI_API_KEY") {
        let scheme = if place.is_openai {
            Scheme::Bearer
        } else {
            Scheme::ApiKey
        };
        (key, scheme)
    } else {
        return Err(missing(
            "Azure OpenAI client requires either an API key or an Azure AD token provider. This can be provided either as a \
             callable api_key or via the credential parameter.",
        ));
    };
    let headers = builder.headers;
    let address = place.address.as_str();
    Ok(Login::new(headers, Some(key), scheme, address, sources))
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
