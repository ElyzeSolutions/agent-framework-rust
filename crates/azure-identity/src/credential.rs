//! The credential of a program.

use std::fmt;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Environment, Secret};
use agent_framework_transport::{CachedCredential, CredentialError, TokenCredential};
use azure_core::http::ClientOptions;
use azure_identity::{
    AzureCliCredential, AzureCliCredentialOptions, AzureDeveloperCliCredential,
    AzureDeveloperCliCredentialOptions, ClientAssertionCredentialOptions, ClientSecretCredential,
    ClientSecretCredentialOptions, Executor, ManagedIdentityCredential,
    ManagedIdentityCredentialOptions, UserAssignedId, WorkloadIdentityCredential,
    WorkloadIdentityCredentialOptions,
};

use crate::chain::Chain;
use crate::failure::Failure;
use crate::process::Programs;
use crate::source::{Made, Source};

const APP: &str = "the app in the environment";
const WORKLOAD: &str = "the workload identity";
const MANAGED: &str = "the managed identity";
const CLI: &str = "the Azure CLI";
const DEVELOPER_CLI: &str = "the Azure Developer CLI";

/// How long `az` and `azd` have for a token.
const PROGRAM_TIME: Duration = Duration::from_secs(30);
/// The service for managed identities. Each virtual machine in Azure has it at this address.
const SERVICE: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)), 80);

/// Gives the tokens of one identity, or of the first one of a chain that works.
///
/// It keeps the tokens until five minutes before their end. A clone shares them.
#[derive(Clone)]
pub struct AzureCredential(Arc<Way>);

enum Way {
    One(&'static str, CachedCredential),
    Chain(Chain),
}

impl AzureCredential {
    fn one(source: Source) -> Self {
        Self(Arc::new(Way::One(
            source.name,
            CachedCredential::new(source),
        )))
    }

    /// Who signed in with `az login` on this computer.
    #[must_use]
    pub fn cli() -> Self {
        Self::cli_with(Arc::new(Programs))
    }

    pub(crate) fn cli_with(programs: Arc<dyn Executor>) -> Self {
        let source = Source::new(CLI, move |tenant| {
            let options = AzureCliCredentialOptions {
                tenant_id: tenant.map(str::to_owned),
                executor: Some(Arc::clone(&programs)),
                ..AzureCliCredentialOptions::default()
            };
            made(CLI, AzureCliCredential::new(Some(options)))
        });
        Self::one(source.optional().limit(PROGRAM_TIME))
    }

    /// Who signed in with `azd auth login` on this computer.
    #[must_use]
    pub fn developer_cli() -> Self {
        Self::developer_cli_with(Arc::new(Programs))
    }

    pub(crate) fn developer_cli_with(programs: Arc<dyn Executor>) -> Self {
        let source = Source::new(DEVELOPER_CLI, move |tenant| {
            let options = AzureDeveloperCliCredentialOptions {
                tenant_id: tenant.map(str::to_owned),
                executor: Some(Arc::clone(&programs)),
            };
            made(
                DEVELOPER_CLI,
                AzureDeveloperCliCredential::new(Some(options)),
            )
        });
        Self::one(source.optional().limit(PROGRAM_TIME))
    }

    /// The identity that Azure gives to the machine or the app that this program runs in. It belongs to one tenant.
    #[must_use]
    pub fn managed_identity() -> Self {
        Self::managed(None, None, ClientOptions::default())
    }

    /// The same for an identity of your own. Azure knows it by this client id.
    #[must_use]
    pub fn managed_identity_of(client_id: impl Into<String>) -> Self {
        Self::managed(Some(client_id.into()), None, ClientOptions::default())
    }

    pub(crate) fn managed(
        client_id: Option<String>,
        look_at: Option<SocketAddr>,
        http: ClientOptions,
    ) -> Self {
        let source = Source::new(MANAGED, move |tenant| {
            if tenant.is_some() {
                let text = "it belongs to one tenant, so it has no token for a chosen one";
                return Err(Failure::missing(MANAGED, text));
            }
            let options = ManagedIdentityCredentialOptions {
                user_assigned_id: client_id.clone().map(UserAssignedId::ClientId),
                client_options: http.clone(),
            };
            made(MANAGED, ManagedIdentityCredential::new(Some(options)))
        });
        Self::one(source.optional().look_at(look_at))
    }

    /// The workload identity of a pod in Kubernetes: `AZURE_TENANT_ID`, `AZURE_CLIENT_ID` and the file in `AZURE_FEDERATED_TOKEN_FILE`.
    #[must_use]
    pub fn workload_identity(environment: &Environment) -> Self {
        Self::workload_with(environment, ClientOptions::default())
    }

    pub(crate) fn workload_with(environment: &Environment, http: ClientOptions) -> Self {
        let environment = environment.clone();
        Self::one(Source::new(WORKLOAD, move |tenant| {
            let read = |name| variable(&environment, name).ok_or_else(|| unset(WORKLOAD, name));
            let options = WorkloadIdentityCredentialOptions {
                token_file_path: Some(read("AZURE_FEDERATED_TOKEN_FILE")?.into()),
                client_id: Some(read("AZURE_CLIENT_ID")?),
                tenant_id: Some(match tenant {
                    Some(tenant) => tenant.to_owned(),
                    None => read("AZURE_TENANT_ID")?,
                }),
                credential_options: ClientAssertionCredentialOptions {
                    client_options: http.clone(),
                },
            };
            made(WORKLOAD, WorkloadIdentityCredential::new(Some(options)))
        }))
    }

    /// An app with a secret: `AZURE_TENANT_ID`, `AZURE_CLIENT_ID` and `AZURE_CLIENT_SECRET`.
    #[must_use]
    pub fn environment(environment: &Environment) -> Self {
        Self::environment_with(environment, ClientOptions::default())
    }

    pub(crate) fn environment_with(environment: &Environment, http: ClientOptions) -> Self {
        let environment = environment.clone();
        Self::one(Source::new(APP, move |tenant| {
            let read = |name| variable(&environment, name).ok_or_else(|| unset(APP, name));
            let id = read("AZURE_CLIENT_ID")?;
            let own_tenant = read("AZURE_TENANT_ID")?;
            let Some(secret) = variable(&environment, "AZURE_CLIENT_SECRET") else {
                if variable(&environment, "AZURE_CLIENT_CERTIFICATE_PATH").is_some() {
                    let text = "an app with a certificate is not supported, use a secret or a managed identity";
                    return Err(Failure::broken(APP, text));
                }
                return Err(unset(APP, "AZURE_CLIENT_SECRET"));
            };
            app(tenant.unwrap_or(&own_tenant), &id, secret, &http)
        }))
    }

    /// An app with a secret that the program has from another place.
    #[must_use]
    pub fn client_secret(
        tenant: impl Into<String>,
        client_id: impl Into<String>,
        secret: impl Into<Secret>,
    ) -> Self {
        let (own_tenant, id, secret) = (tenant.into(), client_id.into(), secret.into());
        Self::one(Source::new(APP, move |tenant| {
            let secret = secret.expose().to_owned();
            let http = ClientOptions::default();
            app(tenant.unwrap_or(&own_tenant), &id, secret, &http)
        }))
    }

    /// A credential of the official library, for a way to sign in that this type does not know. It has no token for a chosen tenant.
    #[must_use]
    pub fn from_library(credential: Arc<dyn azure_core::credentials::TokenCredential>) -> Self {
        const NAME: &str = "the credential of the program";
        Self::one(Source::new(NAME, move |tenant| {
            if tenant.is_some() {
                return Err(Failure::missing(NAME, "it cannot choose a tenant"));
            }
            Ok(Arc::clone(&credential))
        }))
    }

    /// Tries these credentials in their order. The first one that gives a token does all later work.
    ///
    /// The chain goes on when a credential is not set up here. It stops with an error when one is set up and gives no token, for example
    /// an app with an old secret. The next one could be another identity with other rights.
    /// After a managed identity and the two programs it always goes on: their errors do not tell the two cases apart.
    #[must_use]
    pub fn chain(credentials: impl IntoIterator<Item = Self>) -> Self {
        let members = credentials.into_iter().collect();
        Self(Arc::new(Way::Chain(Chain::new(members))))
    }

    /// The usual chain, with the variables of the process, as `DefaultAzureCredential` in the other languages:
    ///
    /// 1. an app in the variables, see [`environment`](Self::environment),
    /// 2. a workload identity, see [`workload_identity`](Self::workload_identity),
    /// 3. a managed identity, the one of `AZURE_CLIENT_ID` when it is set,
    /// 4. the Azure CLI,
    /// 5. the Azure Developer CLI.
    ///
    /// `AZURE_TOKEN_CREDENTIALS` makes it shorter: `prod` takes 1 to 3, `dev` takes 4 and 5, and a name such as `AzureCliCredential` takes
    /// one. Use `prod` or one credential in production, so that a missing identity is an error and not a search.
    ///
    /// # Errors
    ///
    /// `AZURE_TOKEN_CREDENTIALS` has another value.
    pub fn default_chain() -> Result<Self> {
        Self::default_chain_of(&Environment::process())
    }

    /// The same with these variables. Only the address of the sign-in and the one of the service for managed identities always come from the
    /// process.
    ///
    /// # Errors
    ///
    /// As for [`default_chain`](Self::default_chain).
    pub fn default_chain_of(environment: &Environment) -> Result<Self> {
        let app = || Self::environment(environment);
        let workload = || Self::workload_identity(environment);
        let managed = || {
            // A computer outside of Azure has nobody at this address, and a request would wait for a long time.
            let is_known = variable(environment, "IDENTITY_ENDPOINT").is_some();
            let look_at = (!is_known).then_some(SERVICE);
            let id = variable(environment, "AZURE_CLIENT_ID");
            Self::managed(id, look_at, ClientOptions::default())
        };
        let wanted = variable(environment, "AZURE_TOKEN_CREDENTIALS").unwrap_or_default();
        Ok(Self::chain(
            match wanted.trim().to_ascii_lowercase().as_str() {
                "" => vec![
                    app(),
                    workload(),
                    managed(),
                    Self::cli(),
                    Self::developer_cli(),
                ],
                "prod" => vec![app(), workload(), managed()],
                "dev" => vec![Self::cli(), Self::developer_cli()],
                "environmentcredential" => vec![app()],
                "workloadidentitycredential" => vec![workload()],
                "managedidentitycredential" => vec![managed()],
                "azureclicredential" => vec![Self::cli()],
                "azuredeveloperclicredential" => vec![Self::developer_cli()],
                _ => {
                    let text = "AZURE_TOKEN_CREDENTIALS must be 'prod', 'dev' or the name of a credential, for example AzureCliCredential";
                    return Err(Error::new(ErrorKind::InvalidValue, text));
                }
            },
        ))
    }
}

impl TokenCredential for AzureCredential {
    fn token<'a>(
        &'a self,
        scope: &'a str,
    ) -> BoxFuture<'a, std::result::Result<String, CredentialError>> {
        match &*self.0 {
            Way::One(_, credential) => credential.token(scope),
            Way::Chain(chain) => Box::pin(chain.token(scope, None)),
        }
    }

    fn token_of_tenant<'a>(
        &'a self,
        scope: &'a str,
        tenant: &'a str,
    ) -> BoxFuture<'a, std::result::Result<String, CredentialError>> {
        match &*self.0 {
            Way::One(_, credential) => credential.token_of_tenant(scope, tenant),
            Way::Chain(chain) => Box::pin(chain.token(scope, Some(tenant))),
        }
    }
}

/// Shows only the ways to sign in.
impl fmt::Debug for AzureCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &*self.0 {
            Way::One(name, _) => write!(f, "AzureCredential({name})"),
            Way::Chain(chain) => f.debug_list().entries(&chain.members).finish(),
        }
    }
}

/// A variable that is set and not empty.
fn variable(environment: &Environment, name: &str) -> Option<String> {
    environment.get(name).filter(|value| !value.is_empty())
}

fn unset(way: &'static str, name: &str) -> Failure {
    Failure::missing(way, format!("{name} is not set"))
}

fn app(tenant: &str, id: &str, secret: String, http: &ClientOptions) -> Made {
    let options = ClientSecretCredentialOptions {
        client_options: http.clone(),
    };
    let credential =
        ClientSecretCredential::new(tenant, id.to_owned(), secret.into(), Some(options));
    made(APP, credential)
}

fn made<C: azure_core::credentials::TokenCredential + 'static>(
    name: &'static str,
    credential: azure_core::Result<Arc<C>>,
) -> Made {
    match credential {
        Ok(credential) => Ok(credential),
        // The library refuses the settings, for example a tenant with a wrong sign.
        Err(error) => Err(Failure::of(name, &error, false)),
    }
}
