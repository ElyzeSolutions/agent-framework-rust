//! Reads a content from JSON.

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::{
    ApprovalRequest, ApprovalResponse, CodeInterpreterCall, CodeInterpreterResult, ComputerCall,
    ComputerResult, ConsentRequest, Content, ContentKind, ErrorContent, FunctionCall,
    FunctionResult, HostedFile, HostedVectorStore, ImageGenerationCall, ImageGenerationResult,
    McpCall, McpResult, MediaContent, OtherContent, ReasoningContent, SearchCall, SearchResult,
    ShellCall, ShellOutput, ShellResult, TextContent, ToolOutput, UsageContent,
};
use crate::{Error, ErrorKind, JsonMap, Raw, Result};

impl<'de> Deserialize<'de> for Content {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::from_json(JsonMap::deserialize(deserializer)?).map_err(D::Error::custom)
    }
}

impl Content {
    /// Reads a content from a JSON object.
    ///
    /// # Errors
    ///
    /// There is no `type`, a field has a wrong type, or two names of a server do not agree.
    pub fn from_json(json: JsonMap) -> Result<Self> {
        let mut fields = Fields(json);
        let type_name: String = fields.take("type")?.unwrap_or_default();
        if type_name.is_empty() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "Content mapping requires 'type'",
            ));
        }
        let annotations = fields.take("annotations")?;
        let additional_properties: JsonMap =
            fields.take("additional_properties")?.unwrap_or_default();
        let user_input_request = fields.take("user_input_request")?.unwrap_or(false);
        let merge_mode = fields.take("merge_mode")?;
        let label = match additional_properties.get("server_label") {
            None | Some(Value::Null) => None,
            Some(Value::String(label)) => Some(label.as_str()).filter(|label| !label.is_empty()),
            Some(_) => return Err(wrong("server_label", "a text")),
        };
        let kind = fields.kind(type_name, label)?;
        let mergeable = matches!(
            kind,
            ContentKind::Text(_)
                | ContentKind::Reasoning(_)
                | ContentKind::FunctionCall(_)
                | ContentKind::Usage(_)
                | ContentKind::CodeInterpreterCall(_)
                | ContentKind::CodeInterpreterResult(_)
        );
        if merge_mode.is_some() && !mergeable {
            let message = format!(
                "Content of type '{}' does not support merge_mode",
                kind.type_name()
            );
            return Err(Error::new(ErrorKind::InvalidValue, message));
        }
        Ok(Self {
            kind,
            annotations,
            additional_properties,
            user_input_request,
            merge_mode,
            raw: Raw::default(),
            unknown: fields.0,
        })
    }
}

/// The fields that nobody has read yet.
struct Fields(JsonMap);

impl Fields {
    /// Takes a field. A field with `null` counts as absent.
    fn take<T: DeserializeOwned>(&mut self, name: &str) -> Result<Option<T>> {
        match self.0.remove(name) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => serde_json::from_value(value).map(Some).map_err(|error| {
                let message = format!("The field '{name}' of a content is not valid: {error}");
                Error::new(ErrorKind::InvalidValue, message)
            }),
        }
    }

    fn text(&mut self, name: &str) -> Result<String> {
        Ok(self.take(name)?.unwrap_or_default())
    }

    fn flag(&mut self, name: &str) -> Result<bool> {
        Ok(self.take(name)?.unwrap_or(false))
    }

    fn kind(&mut self, type_name: String, label: Option<&str>) -> Result<ContentKind> {
        Ok(match type_name.as_str() {
            "text" => ContentKind::Text(TextContent {
                text: self.text("text")?,
            }),
            "text_reasoning" => ContentKind::Reasoning(ReasoningContent {
                id: self.take("id")?,
                text: self.take("text")?,
                protected_data: self.take("protected_data")?,
                status: self.take("status")?,
            }),
            "data" => ContentKind::Data(self.media()?),
            "uri" => ContentKind::Uri(self.media()?),
            "error" => ContentKind::Error(ErrorContent {
                message: self.take("message")?,
                error_code: self.take("error_code")?,
                error_details: self.take("error_details")?,
            }),
            "function_call" => ContentKind::FunctionCall(self.function_call(label)?),
            "function_result" => ContentKind::FunctionResult(FunctionResult {
                call_id: self.text("call_id")?,
                exception: self.take("exception")?,
                result: self.0.remove("result").filter(|result| !result.is_null()),
                items: self.take("items")?,
                status: self.take("status")?,
                id: self.take("id")?,
            }),
            "usage" => ContentKind::Usage(UsageContent {
                usage_details: self.take("usage_details")?.unwrap_or_default(),
            }),
            "hosted_file" => ContentKind::HostedFile(HostedFile {
                file_id: self.text("file_id")?,
                media_type: self.take("media_type")?,
                name: self.take("name")?,
            }),
            "hosted_vector_store" => ContentKind::HostedVectorStore(HostedVectorStore {
                vector_store_id: self.text("vector_store_id")?,
            }),
            "function_approval_request" => ContentKind::ApprovalRequest(ApprovalRequest {
                id: self.text("id")?,
                function_call: self
                    .take("function_call")?
                    .ok_or_else(|| wrong("function_call", "a call"))?,
            }),
            "function_approval_response" => ContentKind::ApprovalResponse(ApprovalResponse {
                id: self.text("id")?,
                approved: self.0.remove("approved") == Some(Value::Bool(true)),
                function_call: self.take("function_call")?,
            }),
            "oauth_consent_request" => ContentKind::ConsentRequest(ConsentRequest {
                consent_link: self.text("consent_link")?,
            }),
            _ => return self.hosted_kind(type_name),
        })
    }

    fn hosted_kind(&mut self, type_name: String) -> Result<ContentKind> {
        Ok(match type_name.as_str() {
            "code_interpreter_tool_call" => ContentKind::CodeInterpreterCall(CodeInterpreterCall {
                call_id: self.take("call_id")?,
                inputs: self.take("inputs")?,
                status: self.take("status")?,
            }),
            "code_interpreter_tool_result" => {
                ContentKind::CodeInterpreterResult(CodeInterpreterResult {
                    call_id: self.take("call_id")?,
                    outputs: self.take("outputs")?,
                    status: self.take("status")?,
                })
            }
            "image_generation_tool_call" => ContentKind::ImageGenerationCall(ImageGenerationCall {
                image_id: self.take("image_id")?,
            }),
            "image_generation_tool_result" => {
                ContentKind::ImageGenerationResult(ImageGenerationResult {
                    image_id: self.take("image_id")?,
                    outputs: self.output("outputs", true),
                })
            }
            "mcp_server_tool_call" => ContentKind::McpCall(McpCall {
                call_id: self.text("call_id")?,
                arguments: self.take("arguments")?,
                tool_name: self.text("tool_name")?,
                server_name: self.take("server_name")?,
            }),
            "mcp_server_tool_result" => ContentKind::McpResult(McpResult {
                call_id: self.text("call_id")?,
                output: self.output("output", false),
            }),
            "search_tool_call" => ContentKind::SearchCall(SearchCall {
                call_id: self.text("call_id")?,
                tool_name: self.text("tool_name")?,
                arguments: self.take("arguments")?,
                status: self.take("status")?,
            }),
            "search_tool_result" => ContentKind::SearchResult(SearchResult {
                call_id: self.text("call_id")?,
                tool_name: self.text("tool_name")?,
                result: self.0.remove("result").filter(|result| !result.is_null()),
                items: self.take("items")?,
                status: self.take("status")?,
            }),
            "shell_tool_call" => ContentKind::ShellCall(ShellCall {
                call_id: self.take("call_id")?,
                commands: self.take("commands")?,
                timeout_ms: self.take("timeout_ms")?,
                max_output_length: self.take("max_output_length")?,
                status: self.take("status")?,
            }),
            "shell_tool_result" => ContentKind::ShellResult(ShellResult {
                call_id: self.take("call_id")?,
                outputs: self.take("outputs")?,
                max_output_length: self.take("max_output_length")?,
            }),
            "shell_command_output" => ContentKind::ShellOutput(ShellOutput {
                stdout: self.take("stdout")?,
                stderr: self.take("stderr")?,
                exit_code: self.take("exit_code")?,
                timed_out: self.take("timed_out")?,
            }),
            "computer_tool_call" => ContentKind::ComputerCall(ComputerCall {
                call_id: self.text("call_id")?,
                informational_only: self.flag("informational_only")?,
                status: self.take("status")?,
                actions: self.take("actions")?.unwrap_or_default(),
                pending_safety_checks: self.take("pending_safety_checks")?,
                id: self.text("id")?,
            }),
            "computer_tool_result" => ContentKind::ComputerResult(ComputerResult {
                call_id: self.text("call_id")?,
                status: self.take("status")?,
                screenshot: self.take("screenshot")?,
                acknowledged_safety_checks: self.take("acknowledged_safety_checks")?,
                id: self.take("id")?,
            }),
            _ => {
                let fields = std::mem::take(&mut self.0);
                ContentKind::Other(OtherContent { type_name, fields })
            }
        })
    }

    fn media(&mut self) -> Result<MediaContent> {
        Ok(MediaContent {
            uri: self.text("uri")?,
            media_type: self.take("media_type")?,
            name: self.take("name")?,
            file_id: self.take("file_id")?,
        })
    }

    /// Old data has no `hosted`. There, the property `server_label` says that the provider runs the call.
    fn function_call(&mut self, label: Option<&str>) -> Result<FunctionCall> {
        let hosted = match self.0.remove("hosted") {
            None => label.is_some(),
            Some(Value::Bool(hosted)) => hosted,
            Some(_) => return Err(wrong("hosted", "true or false")),
        };
        let mut server_name: Option<String> = self.take("server_name")?;
        match (&server_name, label) {
            (None, Some(label)) => server_name = Some(label.to_owned()),
            (Some(name), Some(label)) if name != label => {
                let message = "The server_name of a function call conflicts with its server_label.";
                return Err(Error::new(ErrorKind::InvalidValue, message));
            }
            _ => {}
        }
        Ok(FunctionCall {
            call_id: self.text("call_id")?,
            name: self.text("name")?,
            arguments: self.take("arguments")?,
            exception: self.take("exception")?,
            informational_only: self.flag("informational_only")?,
            server_name,
            status: self.take("status")?,
            hosted,
            id: self.take("id")?,
        })
    }

    /// The output of a tool can be any JSON. An object is a content only when nothing gets lost: writing the content must give
    /// the same object. `alone` says whether one object, not in a list, can be a content too.
    fn output(&mut self, name: &str, alone: bool) -> Option<ToolOutput> {
        match self.0.remove(name)? {
            Value::Null => None,
            Value::Array(items) => Some(ToolOutput::List(
                items.into_iter().map(read_output).collect(),
            )),
            object @ Value::Object(_) if alone => Some(read_output(object)),
            other => Some(ToolOutput::Json(other)),
        }
    }
}

fn read_output(value: Value) -> ToolOutput {
    let Value::Object(object) = &value else {
        return ToolOutput::Json(value);
    };
    let content = Content::from_json(object.clone()).ok().filter(|content| {
        let known = !matches!(content.kind, ContentKind::Other(_)) && content.unknown.is_empty();
        known && serde_json::to_value(content).is_ok_and(|written| written == value)
    });
    match content {
        Some(content) => ToolOutput::Content(Box::new(content)),
        None => ToolOutput::Json(value),
    }
}

fn wrong(field: &str, expected: &str) -> Error {
    let message = format!("The field '{field}' of a content must be {expected}.");
    Error::new(ErrorKind::InvalidValue, message)
}
