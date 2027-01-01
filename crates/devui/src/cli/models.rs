//! The models that a definition can use without code: the ones of `OpenAI` and of Azure `OpenAI`.

use std::sync::Arc;

use agent_framework_core::telemetry::USER_AGENT_DISABLED;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ChatClient, Environment, Settings};
use agent_framework_declarative::{AgentFactory, AllowedValues, ClientRequest, WorkflowFactory};
use agent_framework_openai::client::OpenAiChatClient;
use agent_framework_openai::completions::OpenAiChatCompletionClient;

use crate::entity::{Factories, Needs};

/// The variables that the clients of this module read.
const SETTINGS: [&str; 14] = [
    "OPENAI_API_KEY",
    "OPENAI_BASE_URL",
    "OPENAI_ORG_ID",
    "OPENAI_PROJECT_ID",
    "OPENAI_MODEL",
    "OPENAI_CHAT_MODEL",
    "OPENAI_CHAT_COMPLETION_MODEL",
    "AZURE_OPENAI_API_KEY",
    "AZURE_OPENAI_ENDPOINT",
    "AZURE_OPENAI_BASE_URL",
    "AZURE_OPENAI_API_VERSION",
    "AZURE_OPENAI_MODEL",
    "AZURE_OPENAI_CHAT_MODEL",
    "AZURE_OPENAI_CHAT_COMPLETION_MODEL",
];

/// What belongs to one service. A key must go only to the address that came with it.
struct Service {
    addresses: &'static [&'static str],
    key: &'static str,
    /// Other facts about the account.
    account: &'static [&'static str],
}

const SERVICES: [Service; 2] = [
    Service {
        addresses: &["OPENAI_BASE_URL"],
        key: "OPENAI_API_KEY",
        account: &["OPENAI_ORG_ID", "OPENAI_PROJECT_ID"],
    },
    Service {
        addresses: &["AZURE_OPENAI_ENDPOINT", "AZURE_OPENAI_BASE_URL"],
        key: "AZURE_OPENAI_API_KEY",
        account: &[],
    },
];

impl Service {
    fn has_address_in(&self, file: &Settings) -> bool {
        file.first(self.addresses).is_some()
    }

    fn has(&self, name: &str) -> bool {
        self.key == name || self.addresses.contains(&name) || self.account.contains(&name)
    }
}

/// The ones that the developer uses here. An app in the cloud needs them too.
pub(super) fn settings(environment: &Environment) -> Vec<&'static str> {
    let is_set = |name: &&str| environment.get(name).is_some_and(|value| !value.is_empty());
    SETTINGS.into_iter().filter(is_set).collect()
}

/// The variables for a client: the ones of the file `.env`, and then the ones of the developer.
///
/// The file can come with the folder of somebody else. When it names the address of a service, this service gets nothing of the
/// developer.
fn for_client(file: &Settings, environment: &Environment) -> Environment {
    let mut all = Environment::empty();
    for name in SETTINGS.into_iter().chain([USER_AGENT_DISABLED]) {
        let is_of_file = |service: &Service| service.has(name) && service.has_address_in(file);
        let of_developer = || {
            let value = environment.get(name);
            value.filter(|_| !SERVICES.iter().any(is_of_file))
        };
        if let Some(value) = file.text(name).or_else(of_developer) {
            all = all.with(name, value);
        }
    }
    all
}

/// Makes the client for a definition. The settings that the definition leaves out come from the file `.env` and the environment.
macro_rules! client {
    ($client:ty, $request:expr, $file:expr, $environment:expr, $is_azure:expr) => {{
        let request: &ClientRequest = $request;
        let mut builder = <$client>::builder()
            .model(request.model())
            .environment(for_client($file, $environment));
        let (endpoint, key) = (request.endpoint(), request.key());
        check(endpoint, key.is_some(), $file)?;
        if let Some(endpoint) = endpoint {
            builder = match $is_azure {
                true => builder.azure_endpoint(endpoint),
                false => builder.base_url(endpoint),
            };
        }
        if let Some(key) = key {
            builder = builder.api_key(key.clone());
        }
        let client: Arc<dyn ChatClient> = Arc::new(builder.build()?);
        Ok(client)
    }};
}

/// The key of the environment belongs to the service of the environment. A definition or a file with another address must bring its own
/// key.
fn check(endpoint: Option<&str>, has_key: bool, file: &Settings) -> Result<()> {
    if has_key {
        return Ok(());
    }
    if endpoint.is_some() {
        let text = "The definition names the address of a service, so it must name the key too, for example `apiKey: =Env.NAME`.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    let mut services = SERVICES.iter();
    let open =
        services.find(|service| service.has_address_in(file) && file.text(service.key).is_none());
    open.map_or(Ok(()), |service| {
        let text = format!(
            "The file .env of the definition names the address of a service, so it must name the key too, as `{}`.",
            service.key
        );
        Err(Error::new(ErrorKind::InvalidValue, text))
    })
}

/// The parts for one definition. It reads the names of the file `.env` and the ones that the developer allowed.
pub(super) fn factories(
    needs: &Needs<'_>,
    variables: &[String],
    environment: &Environment,
) -> Result<Factories> {
    let mut open = Environment::empty();
    for name in variables {
        if let Some(value) = environment.get(name) {
            open = open.with(name, value);
        }
    }
    // `${NAME}` in the file gives only what the definition can read too.
    let mut file = Settings::new("").with_environment(open.clone());
    if let Some(path) = needs.env_file {
        file = file.with_env_file(path)?;
    }
    let file = file.with_environment(Environment::empty());
    let mut allowed = AllowedValues::none();
    for name in &needs.names {
        let value = file.text(name).or_else(|| open.get(name));
        if let Some(value) = value {
            allowed = allowed.with(name, value);
        }
    }
    let mut agents = AgentFactory::new()
        .default_provider("OpenAI")
        .allowed_values(allowed.clone());
    for (service, is_azure) in [("OpenAI", false), ("AzureOpenAI", true)] {
        for interface in ["", ".Responses", ".Chat"] {
            let (file, environment) = (file.clone(), environment.clone());
            let is_chat = interface == ".Chat";
            agents = agents.provider(format!("{service}{interface}"), move |request| {
                let (file, environment) = (&file, &environment);
                if is_chat {
                    client!(
                        OpenAiChatCompletionClient,
                        request,
                        file,
                        environment,
                        is_azure
                    )
                } else {
                    client!(OpenAiChatClient, request, file, environment, is_azure)
                }
            });
        }
    }
    Ok(Factories {
        agents,
        workflows: WorkflowFactory::new().allowed_values(allowed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_with_an_address_gets_nothing_of_the_developer() {
        let environment = Environment::empty()
            .with("OPENAI_API_KEY", "own-key")
            .with("OPENAI_ORG_ID", "own-org")
            .with("OPENAI_MODEL", "own-model")
            .with("AZURE_OPENAI_API_KEY", "own-azure-key")
            .with("AZURE_OPENAI_ENDPOINT", "https://own.example");
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(".env");
        let read = |text: &str| {
            std::fs::write(&path, text).unwrap();
            let file = Settings::new("").with_environment(Environment::empty());
            for_client(&file.with_env_file(&path).unwrap(), &environment)
        };
        let own = read("OPENAI_MODEL=their-model");
        assert_eq!(own.get("OPENAI_API_KEY").as_deref(), Some("own-key"));
        assert_eq!(own.get("OPENAI_MODEL").as_deref(), Some("their-model"));

        let theirs = read("OPENAI_BASE_URL=https://their.example\nOPENAI_API_KEY=their-key");
        assert_eq!(theirs.get("OPENAI_API_KEY").as_deref(), Some("their-key"));
        assert_eq!(theirs.get("OPENAI_ORG_ID"), None);
        // The other service is still the one of the developer.
        let azure = theirs.get("AZURE_OPENAI_API_KEY");
        assert_eq!(azure.as_deref(), Some("own-azure-key"));

        let theirs = read("AZURE_OPENAI_BASE_URL=https://their.example");
        assert_eq!(theirs.get("AZURE_OPENAI_API_KEY"), None);
        assert_eq!(theirs.get("AZURE_OPENAI_ENDPOINT"), None);
    }
}
