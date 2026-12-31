//! What another service with the same API can do in its own way.

use agent_framework_core::ChatRequest;
use agent_framework_core::types::{Content, JsonMap, Result};

use super::RequestBody;

/// Changes the request for a service that speaks this API with differences. Each method has the behavior of OpenAI as its default.
///
/// It must give the same result for the same input. Else the prompt cache of the service does not work.
pub trait Dialect: Send + Sync {
    /// False when the service knows the model itself, for example from an agent that it keeps.
    fn needs_model(&self) -> bool {
        true
    }

    /// False when the output of a function can only be a text. Then the images and files of a result are left out, with a warning.
    fn takes_rich_output(&self) -> bool {
        true
    }

    /// The item for reasoning without encrypted content. `None` means that the service cannot take it back.
    fn reasoning_item(&self, id: &str, parts: &[&Content]) -> Option<JsonMap> {
        let _ = (id, parts);
        None
    }

    /// Changes the JSON of a tool that the service runs. It runs one time for each tool, also for a tool of the open option `tools`,
    /// which can be a function.
    ///
    /// # Errors
    ///
    /// The service has no such tool.
    fn service_tool(&self, tool: JsonMap) -> Result<JsonMap> {
        Ok(tool)
    }

    /// Changes the complete body before it is sent.
    ///
    /// # Errors
    ///
    /// The service cannot take this request.
    fn finish(&self, body: &mut RequestBody, request: &ChatRequest) -> Result<()> {
        let _ = (body, request);
        Ok(())
    }
}

/// The service of OpenAI, also at Azure.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenAi;

impl Dialect for OpenAi {}
