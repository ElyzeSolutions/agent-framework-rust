//! What another service with the same API can do in its own way.

use agent_framework_core::types::{Content, Error, JsonMap, Message, Result};
use agent_framework_core::{BoxFuture, ChatRequest};
use serde_json::Value;

use super::CompletionBody;
use crate::request::OpenAi;

/// Changes requests, answers and errors for a service that speaks this API with differences. Each method has the behavior of `OpenAI` as
/// its default.
///
/// What it does to a request must be the same for the same input. Else the prompt cache of the service does not work.
pub trait CompletionDialect: Send + Sync {
    /// False when the service knows the model itself.
    fn needs_model(&self) -> bool {
        true
    }

    /// The field in which the service sends the reasoning of the model as a text, for example `reasoning_content`.
    ///
    /// The text becomes a reasoning of the framework. It goes back to the service in the same field, because some services refuse a turn
    /// with a call when it is missing.
    fn reasoning_field(&self) -> Option<&str> {
        None
    }

    /// Changes what one message became. It runs one time for each message, also for instructions. `written` can be empty, and it can
    /// have more than one element: each result of a tool is one.
    ///
    /// # Errors
    ///
    /// The service cannot take this message.
    fn message(&self, message: &Message, written: &mut Vec<JsonMap>) -> Result<()> {
        let _ = (message, written);
        Ok(())
    }

    /// Changes the JSON of a tool that the service runs.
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
    fn finish(&self, body: &mut CompletionBody, request: &ChatRequest) -> Result<()> {
        let _ = (body, request);
        Ok(())
    }

    /// Work before a request is sent, for example to load the model. It runs for each request, so it must know when nothing is to do.
    fn before_request<'a>(&'a self, model: Option<&'a str>) -> BoxFuture<'a, Result<()>> {
        let _ = model;
        Box::pin(std::future::ready(Ok(())))
    }

    /// Changes the contents of one choice. `message` is what the service sent: a whole message, or the next piece of it in a stream.
    ///
    /// # Errors
    ///
    /// The service sent something that is not an answer.
    fn contents(&self, message: &Value, contents: &mut Vec<Content>) -> Result<()> {
        let _ = (message, contents);
        Ok(())
    }

    /// Changes an error of the service or of the connection, for example its text.
    fn explain(&self, error: Error) -> Error {
        error
    }
}

impl CompletionDialect for OpenAi {}

/// For a service that sends the reasoning of the model as a text. The value is the name of the field, for example `reasoning_content` or
/// `reasoning`.
#[derive(Debug, Clone, Copy)]
pub struct ReasoningField(pub &'static str);

impl CompletionDialect for ReasoningField {
    fn reasoning_field(&self) -> Option<&str> {
        Some(self.0)
    }
}
