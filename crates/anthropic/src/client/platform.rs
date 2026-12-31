//! The Claude API, Microsoft Foundry and Google Vertex AI.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{Secret, Settings};
use agent_framework_transport::{ScopedToken, TokenCredential, encoded, fixed_token};

use super::AnthropicClient;
use super::builder::{
    AnthropicClientBuilder, Common, Found, excluded, filled, filled_secret, missing, with_slash,
};
use super::route::Route;
use super::wire::{Key, Login};

/// The version of the API that this client knows.
const VERSION: &str = "2026-10-21";
const CLAUDE_URL: &str = "https://api.anthropic.com/";
const FOUNDRY_SCOPE: &str = "https://ai.azure.com/.default";
const VERTEX_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";

/// The API of Anthropic itself. Its settings are `ANTHROPIC_API_KEY` and `ANTHROPIC_BASE_URL`.
#[derive(Debug, Default)]
pub struct ClaudeApi(());

/// Claude at Microsoft Foundry. Its settings are `ANTHROPIC_FOUNDRY_API_KEY`, and `ANTHROPIC_FOUNDRY_RESOURCE` or
/// `ANTHROPIC_FOUNDRY_BASE_URL`.
#[derive(Debug, Default)]
pub struct Foundry {
    resource: Option<String>,
}

/// Claude at Google Vertex AI. Its settings are `CLOUD_ML_REGION`, `ANTHROPIC_VERTEX_PROJECT_ID` and `ANTHROPIC_VERTEX_BASE_URL`.
#[derive(Debug, Default)]
pub struct Vertex {
    region: Option<String>,
    project: Option<String>,
}

macro_rules! keys {
    ($($platform:ty),*) => {
        $(impl AnthropicClientBuilder<$platform> {
            /// The key as a text.
            #[must_use]
            pub fn api_key(mut self, key: impl Into<Secret>) -> Self {
                self.common.key = filled_secret(key).map(text_key);
                self
            }

            /// A key that can change. The client asks for it before each request.
            #[must_use]
            pub fn api_key_provider(mut self, provider: impl TokenCredential + 'static) -> Self {
                self.common.key = Some(Arc::new(ScopedToken::new(Arc::new(provider), "")));
                self
            }

            /// Signs in with a token in place of a key.
            #[must_use]
            pub fn credential(mut self, credential: impl TokenCredential + 'static) -> Self {
                self.common.credential = Some(Arc::new(credential));
                self
            }
        })*
    };
}

keys!(ClaudeApi, Foundry);

#[expect(clippy::needless_pass_by_value, reason = "it is used up in a chain")]
fn text_key(key: Secret) -> Key {
    fixed_token(key.expose())
}

/// A token wins over a key. `None`: there is neither.
fn login(
    common: &mut Common,
    sources: &Settings,
    variable: &str,
    headers: &'static [&'static str],
    scope: &'static str,
) -> Option<Login> {
    if let Some(credential) = common.credential.take() {
        return Some(Login::Bearer(Arc::new(ScopedToken::new(credential, scope))));
    }
    let key = common.key.take();
    let key = key.or_else(|| sources.text(variable).map(|key| fixed_token(&key)));
    if let Some(key) = key {
        return Some(Login::Key(key, headers));
    }
    common.given.is_some().then_some(Login::Missing(""))
}

impl AnthropicClientBuilder<ClaudeApi> {
    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// There is no key, or the address is not a URL.
    pub fn build(self) -> Result<AnthropicClient> {
        let mut common = self.common;
        let sources = common.open()?;
        let login = login(
            &mut common,
            &sources,
            "ANTHROPIC_API_KEY",
            &["x-api-key"],
            "",
        );
        let login = login.ok_or_else(|| {
            missing(
                "Anthropic API key is required. Set via 'api_key' parameter or 'ANTHROPIC_API_KEY' environment variable.",
            )
        })?;
        let address = common.base_url.take();
        let address = address.or_else(|| sources.text("ANTHROPIC_BASE_URL"));
        let found = Found {
            provider: "anthropic",
            address: with_slash(address.as_deref().unwrap_or(CLAUDE_URL)),
            api_version: common
                .api_version
                .take()
                .unwrap_or_else(|| VERSION.to_owned()),
            route: Route::Messages,
            login,
        };
        common.connect(found, &sources)
    }
}

impl AnthropicClientBuilder<Foundry> {
    /// The name of the resource at Azure. The address of the API comes from it.
    #[must_use]
    pub fn resource(mut self, name: impl Into<String>) -> Self {
        self.platform.resource = filled(name);
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// The resource or the credentials are missing, or there is a resource and an address.
    pub fn build(self) -> Result<AnthropicClient> {
        let (mut common, mut resource) = (self.common, self.platform.resource);
        let sources = common.open()?;
        let mut address = common.base_url.take();
        if address.is_some() && resource.is_some() {
            return Err(excluded("base_url and resource are mutually exclusive"));
        }
        // What the program says wins over the other setting in the environment.
        if address.is_none() && resource.is_none() {
            resource = sources.text("ANTHROPIC_FOUNDRY_RESOURCE");
            address = sources
                .text("ANTHROPIC_FOUNDRY_BASE_URL")
                .filter(|_| resource.is_none());
        }
        let address = match (address, resource) {
            (Some(address), _) => with_slash(&address),
            (None, Some(name)) => {
                format!(
                    "https://{}.services.ai.azure.com/anthropic/",
                    encoded(&name)
                )
            }
            (None, None) if common.given.is_some() => String::new(),
            (None, None) => {
                return Err(missing(
                    "Anthropic Foundry requires either `resource`/`ANTHROPIC_FOUNDRY_RESOURCE` or \
                     `base_url`/`ANTHROPIC_FOUNDRY_BASE_URL`.",
                ));
            }
        };
        let headers = &["x-api-key", "api-key"];
        let variable = "ANTHROPIC_FOUNDRY_API_KEY";
        let login = login(&mut common, &sources, variable, headers, FOUNDRY_SCOPE);
        let login = login.ok_or_else(|| {
            missing(
                "Anthropic Foundry requires an API key or a token. Set 'api_key', 'credential' or the environment variable \
                 'ANTHROPIC_FOUNDRY_API_KEY'.",
            )
        })?;
        let found = Found {
            provider: "azure.ai.foundry",
            address,
            api_version: common
                .api_version
                .take()
                .unwrap_or_else(|| VERSION.to_owned()),
            route: Route::Messages,
            login,
        };
        common.connect(found, &sources)
    }
}

impl AnthropicClientBuilder<Vertex> {
    /// The region, for example `europe-west1`, `eu`, `us` or `global`.
    #[must_use]
    pub fn region(mut self, region: impl Into<String>) -> Self {
        self.platform.region = filled(region);
        self
    }

    /// The id of the project at Google Cloud.
    #[must_use]
    pub fn project_id(mut self, project: impl Into<String>) -> Self {
        self.platform.project = filled(project);
        self
    }

    /// A token for one hour or less. For a program that runs longer, use [`credential`](Self::credential).
    #[must_use]
    pub fn access_token(mut self, token: impl Into<Secret>) -> Self {
        self.common.key = filled_secret(token).map(text_key);
        self
    }

    /// Gives a token for each request.
    #[must_use]
    pub fn credential(mut self, credential: impl TokenCredential + 'static) -> Self {
        self.common.key = Some(Arc::new(ScopedToken::new(
            Arc::new(credential),
            VERTEX_SCOPE,
        )));
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// # Errors
    ///
    /// The region or the project is missing.
    pub fn build(self) -> Result<AnthropicClient> {
        let (mut common, platform) = (self.common, self.platform);
        let sources = common.open()?;
        let region = platform.region.or_else(|| sources.text("CLOUD_ML_REGION"));
        let region = region.ok_or_else(|| {
            missing(
                "No region was given. The client should be instantiated with the `region` argument or the `CLOUD_ML_REGION` \
                 environment variable should be set.",
            )
        })?;
        let project = platform.project;
        let project = project.or_else(|| sources.text("ANTHROPIC_VERTEX_PROJECT_ID"));
        let project = project.ok_or_else(|| {
            missing(
                "No project_id was given. The client should be instantiated with the `project_id` argument or the \
                 `ANTHROPIC_VERTEX_PROJECT_ID` environment variable should be set.",
            )
        })?;
        let address = common.base_url.take();
        let address = address.or_else(|| sources.text("ANTHROPIC_VERTEX_BASE_URL"));
        let host = match region.as_str() {
            "global" => "aiplatform.googleapis.com".to_owned(),
            "us" | "eu" => format!("aiplatform.{region}.rep.googleapis.com"),
            region => format!("{}-aiplatform.googleapis.com", encoded(region)),
        };
        let address = address.unwrap_or_else(|| format!("https://{host}/v1"));
        let login = match common.key.take() {
            Some(key) => Login::Bearer(key),
            None => Login::Missing(
                "Vertex AI needs an access token: give 'access_token' or 'credential' to the client",
            ),
        };
        let found = Found {
            provider: "google.vertex.ai",
            address: with_slash(&address),
            api_version: common
                .api_version
                .take()
                .unwrap_or_else(|| VERSION.to_owned()),
            route: Route::Vertex { region, project },
            login,
        };
        common.connect(found, &sources)
    }
}
