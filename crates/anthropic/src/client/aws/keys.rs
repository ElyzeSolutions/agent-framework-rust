//! The keys of Amazon. Nothing here shows a secret.

use std::fmt;
use std::sync::Arc;
use std::time::SystemTime;

use agent_framework_core::Secret;
use agent_framework_transport::{BoxFuture, TransportError, TransportErrorKind, TransportRequest};
use http::Uri;

use super::super::credential::CredentialError;
use super::sign::{Target, sign};

/// A key of Amazon with its secret.
#[derive(Clone)]
pub struct AwsKeys {
    pub(super) access_key: String,
    pub(super) secret_key: Secret,
    pub(super) session_token: Option<Secret>,
}

impl AwsKeys {
    /// The id of the key and its secret.
    pub fn new(access_key: impl Into<String>, secret_key: impl Into<Secret>) -> Self {
        Self {
            access_key: access_key.into(),
            secret_key: secret_key.into(),
            session_token: None,
        }
    }

    /// The token of keys that live for a short time.
    #[must_use]
    pub fn with_session_token(mut self, token: impl Into<Secret>) -> Self {
        self.session_token = Some(token.into()).filter(|token| !token.is_empty());
        self
    }
}

impl fmt::Debug for AwsKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AwsKeys(***)")
    }
}

/// Gives the keys for each request. The client keeps none of them, so keep them yourself until they are old.
pub trait AwsCredentials: Send + Sync {
    /// Returns the keys that are good now.
    fn keys(&self) -> BoxFuture<'_, Result<AwsKeys, CredentialError>>;
}

struct FromFn<F>(F);

impl<F, B> AwsCredentials for FromFn<F>
where
    F: Fn() -> B + Send + Sync,
    B: Future<Output = Result<AwsKeys, CredentialError>> + Send + 'static,
{
    fn keys(&self) -> BoxFuture<'_, Result<AwsKeys, CredentialError>> {
        Box::pin((self.0)())
    }
}

/// Keys of an async function.
pub fn aws_keys_from<F, B>(give: F) -> impl AwsCredentials
where
    F: Fn() -> B + Send + Sync,
    B: Future<Output = Result<AwsKeys, CredentialError>> + Send + 'static,
{
    FromFn(give)
}

/// How a client shows Amazon who it is.
pub(in crate::client) enum AwsLogin {
    Keys(AwsKeys),
    Provider(Arc<dyn AwsCredentials>),
    Bearer(Secret),
    /// There are no keys, and this is why.
    Missing(String),
}

impl fmt::Debug for AwsLogin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Keys(_) => "Keys(***)",
            Self::Provider(_) => "Provider",
            Self::Bearer(_) => "Bearer(***)",
            Self::Missing(_) => "Missing",
        })
    }
}

/// Signs each request.
#[derive(Debug)]
pub(in crate::client) struct Signer {
    pub(super) login: AwsLogin,
    pub(super) region: String,
}

impl Signer {
    /// Adds the signature. After it, nothing may change the request.
    pub(in crate::client) async fn sign(
        &self,
        request: &mut TransportRequest,
        address: &Uri,
    ) -> Result<(), TransportError> {
        let failed = |text: String| TransportError::new(TransportErrorKind::Credential, text);
        let given;
        let keys = match &self.login {
            AwsLogin::Keys(keys) => keys,
            AwsLogin::Provider(provider) => {
                given = provider.keys().await.map_err(|error| {
                    failed("there are no keys for Amazon".to_owned()).with_source(error)
                })?;
                &given
            }
            AwsLogin::Missing(why) => return Err(failed(why.clone())),
            AwsLogin::Bearer(_) => {
                return Err(failed("a key for Bedrock has no signature".to_owned()));
            }
        };
        let target = Target {
            address,
            region: &self.region,
            service: "bedrock",
        };
        sign(request, &target, keys, SystemTime::now())
            .map_err(|_| failed("a key has a letter that a header cannot have".to_owned()))
    }
}
