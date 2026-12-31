//! Claude at Amazon Bedrock: its settings and its credentials.

mod keys;
mod profile;
mod sign;

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{Secret, Settings};
use agent_framework_transport::encoded;

pub use keys::{AwsCredentials, AwsKeys, aws_keys_from};
pub(super) use keys::{AwsLogin, Signer};

use super::AnthropicClient;
use super::builder::{AnthropicClientBuilder, Found, filled, filled_secret, missing, with_slash};
use super::credential::Key;
use super::route::Route;
use super::wire::Login;
use profile::Profile;

/// The version for Bedrock. Older models there know no other one.
const VERSION: &str = "bedrock-2023-05-31";
const DEFAULT_REGION: &str = "us-east-1";

/// Claude at Amazon Bedrock.
///
/// The settings are the ones of other programs for Amazon: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, `AWS_SESSION_TOKEN`,
/// `AWS_BEARER_TOKEN_BEDROCK`, `AWS_PROFILE`, `AWS_REGION` or `AWS_DEFAULT_REGION`, and `ANTHROPIC_BEDROCK_BASE_URL`. The keys and
/// the region can also come from the files of a profile. A profile with a login or a role needs
/// [`credentials`](AnthropicClientBuilder::credentials).
#[derive(Debug, Default)]
pub struct Bedrock {
    access_key: Option<String>,
    secret_key: Option<Secret>,
    session_token: Option<Secret>,
    region: Option<String>,
    profile: Option<String>,
    login: Option<AwsLogin>,
}

impl AnthropicClientBuilder<Bedrock> {
    /// The id of the access key.
    #[must_use]
    pub fn aws_access_key(mut self, key: impl Into<String>) -> Self {
        self.platform.access_key = filled(key);
        self
    }

    /// The secret of the access key.
    #[must_use]
    pub fn aws_secret_key(mut self, key: impl Into<Secret>) -> Self {
        self.platform.secret_key = filled_secret(key);
        self
    }

    /// The token of keys that live for a short time.
    #[must_use]
    pub fn aws_session_token(mut self, token: impl Into<Secret>) -> Self {
        self.platform.session_token = filled_secret(token);
        self
    }

    /// The region, for example `eu-west-1`.
    #[must_use]
    pub fn aws_region(mut self, region: impl Into<String>) -> Self {
        self.platform.region = filled(region);
        self
    }

    /// The name of the profile in the files of Amazon.
    #[must_use]
    pub fn aws_profile(mut self, name: impl Into<String>) -> Self {
        self.platform.profile = filled(name);
        self
    }

    /// A key for Bedrock alone, without a signature.
    #[must_use]
    pub fn api_key(mut self, key: impl Into<Secret>) -> Self {
        self.platform.login = filled_secret(key).map(AwsLogin::Bearer);
        self
    }

    /// Gives the keys for each request, for example from a role.
    #[must_use]
    pub fn credentials(mut self, credentials: impl AwsCredentials + 'static) -> Self {
        self.platform.login = Some(AwsLogin::Provider(Arc::new(credentials)));
        self
    }

    /// Reads the settings and makes the client. No request is sent.
    ///
    /// Without credentials, the first request fails.
    ///
    /// # Errors
    ///
    /// One of the two keys is missing, or a file of settings cannot be read.
    pub fn build(self) -> Result<AnthropicClient> {
        let (mut common, mut platform) = (self.common, self.platform);
        let sources = common.open()?;
        let name = platform
            .profile
            .take()
            .or_else(|| sources.text("AWS_PROFILE"));
        let profile = Profile::find(name.as_deref(), &sources);
        let region = platform.region.take();
        let region = region
            .or_else(|| sources.first(&["AWS_REGION", "AWS_DEFAULT_REGION"]))
            .or_else(|| profile.region.clone())
            .unwrap_or_else(|| {
                tracing::warn!("No AWS region specified, defaulting to us-east-1");
                DEFAULT_REGION.to_owned()
            });
        let address = common.base_url.take();
        let address = address.or_else(|| sources.text("ANTHROPIC_BEDROCK_BASE_URL"));
        let address = address.unwrap_or_else(|| {
            format!("https://bedrock-runtime.{}.amazonaws.com", encoded(&region))
        });
        let login = match login(platform, &sources, name.is_some(), profile)? {
            AwsLogin::Bearer(key) => Login::Bearer(Key::Text(key), ""),
            login => Login::Aws(Signer { login, region }),
        };
        let version = common.api_version.take();
        let found = Found {
            provider: "aws.bedrock",
            address: with_slash(&address),
            api_version: version.unwrap_or_else(|| VERSION.to_owned()),
            route: Route::Bedrock,
            login,
        };
        common.connect(found, &sources)
    }
}

fn login(
    given: Bedrock,
    sources: &Settings,
    has_named_profile: bool,
    profile: Profile,
) -> Result<AwsLogin> {
    if let Some(login) = given.login {
        return Ok(login);
    }
    let access = given
        .access_key
        .or_else(|| sources.text("AWS_ACCESS_KEY_ID"));
    let secret = given
        .secret_key
        .or_else(|| sources.text("AWS_SECRET_ACCESS_KEY").map(Secret::from));
    match (access, secret) {
        (Some(access), Some(secret)) => {
            let token = given
                .session_token
                .or_else(|| sources.text("AWS_SESSION_TOKEN").map(Secret::from));
            let mut keys = AwsKeys::new(access, secret);
            keys.session_token = token;
            return Ok(AwsLogin::Keys(keys));
        }
        (None, None) => {}
        _ => {
            return Err(missing(
                "Amazon Bedrock needs both keys: 'aws_access_key' and 'aws_secret_key', or the environment variables \
                 'AWS_ACCESS_KEY_ID' and 'AWS_SECRET_ACCESS_KEY'.",
            ));
        }
    }
    let bearer = sources.text("AWS_BEARER_TOKEN_BEDROCK");
    if let Some(key) = bearer.filter(|_| !has_named_profile) {
        return Ok(AwsLogin::Bearer(key.into()));
    }
    Ok(profile
        .keys
        .map_or(AwsLogin::Missing(profile.problem), AwsLogin::Keys))
}
