//! The models that a definition can use without code: the ones of `OpenAI` and of Azure `OpenAI`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ChatClient, Environment};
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

/// The ones that the developer uses here. An app in the cloud needs them too.
pub(super) fn settings(environment: &Environment) -> Vec<&'static str> {
    let is_set = |name: &&str| environment.get(name).is_some_and(|value| !value.is_empty());
    SETTINGS.into_iter().filter(is_set).collect()
}

/// Makes the client for a definition. The settings that the definition leaves out come from the file `.env` and the environment.
macro_rules! client {
    ($client:ty, $request:expr, $env_file:expr, $is_azure:expr) => {{
        let request: &ClientRequest = $request;
        let mut builder = <$client>::builder().model(request.model());
        if let Some(file) = $env_file {
            builder = builder.env_file(file);
        }
        let (endpoint, key) = (request.endpoint(), request.key());
        check(endpoint, key.is_some())?;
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

/// The key of the environment belongs to the service of the environment. A definition with another address must bring its own key.
fn check(endpoint: Option<&str>, has_key: bool) -> Result<()> {
    if endpoint.is_some() && !has_key {
        let text = "The definition names the address of a service, so it must name the key too, for example `apiKey: =Env.NAME`.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Ok(())
}

/// The parts for one definition. It reads the names of the file `.env` and the ones that the developer allowed.
pub(super) fn factories(needs: &Needs<'_>, variables: &[String]) -> Factories {
    let mut allowed = AllowedValues::none();
    for name in &needs.names {
        let from_file = needs.file.text(name);
        let is_allowed = variables.contains(name);
        let value = from_file.or_else(|| needs.settings.text(name).filter(|_| is_allowed));
        if let Some(value) = value {
            allowed = allowed.with(name, value);
        }
    }
    let mut agents = AgentFactory::new()
        .default_provider("OpenAI")
        .allowed_values(allowed.clone());
    for (service, is_azure) in [("OpenAI", false), ("AzureOpenAI", true)] {
        for interface in ["", ".Responses", ".Chat"] {
            let env_file: Option<PathBuf> = needs.env_file.map(Path::to_owned);
            let is_chat = interface == ".Chat";
            agents = agents.provider(format!("{service}{interface}"), move |request| {
                let env_file = env_file.clone();
                if is_chat {
                    client!(OpenAiChatCompletionClient, request, env_file, is_azure)
                } else {
                    client!(OpenAiChatClient, request, env_file, is_azure)
                }
            });
        }
    }
    Factories {
        agents,
        workflows: WorkflowFactory::new().allowed_values(allowed),
    }
}
