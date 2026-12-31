//! What the example programs share: the model.
//!
//! Your own program needs only one line of this, for example `OpenAiChatClient::from_environment()?`.

use std::sync::Arc;

use agent_framework::anthropic::client::AnthropicClient;
use agent_framework::azure_identity::AzureCredential;
use agent_framework::core::Settings;
use agent_framework::ollama::OllamaChatClient;
use agent_framework::openai::client::OpenAiChatClient;
use agent_framework::{ChatClient, Error, ErrorKind, Result};

/// The model that the environment names.
///
/// `AGENT_PROVIDER` is `openai`, `azure`, `anthropic` or `ollama`. Without it, it is `openai`. Each client reads its
/// own variables. The page `docs/getting-started.md` lists them.
///
/// # Errors
///
/// The provider is unknown, or a variable of it is missing.
pub fn chat_client() -> Result<Arc<dyn ChatClient>> {
    client_of(&Settings::new("AGENT_"))
}

fn client_of(settings: &Settings) -> Result<Arc<dyn ChatClient>> {
    let provider = settings.text("provider");
    match provider.as_deref().unwrap_or("openai") {
        "openai" => Ok(Arc::new(OpenAiChatClient::from_environment()?)),
        // No key: on your computer `az login` is enough, and in Azure the program has an identity.
        "azure" => {
            let client = OpenAiChatClient::builder().credential(AzureCredential::default_chain()?);
            Ok(Arc::new(client.build()?))
        }
        "anthropic" => Ok(Arc::new(AnthropicClient::from_environment()?)),
        "ollama" => Ok(Arc::new(OllamaChatClient::from_environment()?)),
        other => {
            let text =
                format!("AGENT_PROVIDER is '{other}'. Use openai, azure, anthropic or ollama.");
            Err(Error::new(ErrorKind::InvalidValue, text))
        }
    }
}

/// The code of the page compiles.
#[cfg(doctest)]
#[doc = include_str!("../../docs/getting-started.md")]
struct GettingStarted;

#[cfg(test)]
mod tests {
    use agent_framework::core::Environment;

    use super::*;

    #[test]
    fn an_unknown_provider_is_an_error_with_the_known_names() {
        let environment = Environment::empty().with("AGENT_PROVIDER", "abacus");
        let settings = Settings::new("AGENT_").with_environment(environment);
        let error = client_of(&settings).err().unwrap().to_string();
        assert!(
            error.contains("abacus") && error.contains("ollama"),
            "{error}"
        );
    }
}
