//! Reads a content from JSON.

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::write::FIELDS;
use super::{
    ApprovalRequest, ApprovalResponse, CodeInterpreterCall, CodeInterpreterResult, ComputerCall,
    ComputerResult, ConsentRequest, Content, ContentKind, ErrorContent, FunctionCall,
    FunctionResult, HostedFile, HostedVectorStore, ImageGenerationCall, ImageGenerationResult,
    McpCall, McpResult, MediaContent, OtherContent, ReasoningContent, SearchCall, SearchResult,
    ShellCall, ShellOutput, ShellResult, TextContent, ToolOutput, UsageContent,
};
use crate::{Error, ErrorKind, JsonMap, Raw, Result};

/// Reads the `contents` of a message or an update.
pub(crate) fn read_contents<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Content>, D::Error> {
    Content::list_from_json(Value::deserialize(deserializer)?).map_err(D::Error::custom)
}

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
        if type_name == "function_call" {
            fields.infer_hosted()?;
        } else if fields.0.get("hosted").is_some_and(|value| !value.is_null()) {
            return Err(wrong("hosted", "absent: only a function_call has it"));
        }
        fields
            .0
            .retain(|name, value| !(value.is_null() && FIELDS.contains(&name.as_str())));
        let annotations = fields.take("annotations")?;
        let additional_properties = fields.take("additional_properties")?.unwrap_or_default();
        check_label(&additional_properties)?;
        let user_input_request = fields.take("user_input_request")?.unwrap_or(false);
        let merge_mode = fields.take("merge_mode")?;
        let raw = fields.take::<Value>("raw_representation")?;
        let kind = fields.kind(type_name)?;
        if merge_mode.is_some() && !kind.can_join() {
            let message = format!(
                "Content of type '{}' does not support merge_mode",
                kind.type_name()
            );
            return Err(Error::new(ErrorKind::InvalidValue, message));
        }
        // Each type that uses this field has taken it. For the others it says nothing, and Python does not write it.
        fields.0.remove("informational_only");
        Ok(Self {
            kind,
            annotations,
            additional_properties,
            user_input_request,
            merge_mode,
            raw: raw.map_or_default(Raw::new),
            unknown: fields.0,
        })
    }

    /// Reads a list in which a text stands for a text part and an object for any part. An empty place is left out.
    ///
    /// One text alone is a list with one part.
    ///
    /// # Errors
    ///
    /// An object is not a content, or the list holds another kind of value.
    pub fn list_from_json(json: Value) -> Result<Vec<Self>> {
        let items = match json {
            Value::Null => return Ok(Vec::new()),
            Value::Array(items) => items,
            one => vec![one],
        };
        let read = |item| match item {
            Value::Null => None,
            Value::String(text) => Some(Ok(Self::text(text))),
            Value::Object(fields) => Some(Self::from_json(fields)),
            _ => {
                let message = "A list of contents can hold only texts and objects.";
                Some(Err(Error::new(ErrorKind::InvalidType, message)))
            }
        };
        items.into_iter().filter_map(read).collect()
    }
}

fn check_label(properties: &JsonMap) -> Result<()> {
    match properties.get("server_label") {
        None | Some(Value::Null | Value::String(_)) => Ok(()),
        Some(_) => Err(wrong("server_label", "a text")),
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

    fn contents(&mut self, name: &str) -> Result<Option<Vec<Content>>> {
        let list = self.take(name)?;
        list.map(Content::list_from_json).transpose()
    }

    fn kind(&mut self, type_name: String) -> Result<ContentKind> {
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
            "data" if self.0.contains_key("data") => {
                return Err(wrong("data", "absent: JSON has the bytes in 'uri'"));
            }
            "data" => ContentKind::Data(self.media()?),
            "uri" => ContentKind::Uri(self.media()?),
            "error" => ContentKind::Error(ErrorContent {
                message: self.take("message")?,
                error_code: self.take("error_code")?,
                error_details: self.take("error_details")?,
            }),
            "function_call" => ContentKind::FunctionCall(self.function_call()?),
            "function_result" => ContentKind::FunctionResult(FunctionResult {
                call_id: self.text("call_id")?,
                exception: self.take("exception")?,
                result: self.0.remove("result").filter(|result| !result.is_null()),
                items: self.contents("items")?,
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
            // Nobody can decide about a request without a call. It must not make the whole message unreadable, so it stays as
            // a content that means nothing here.
            "function_approval_request" if !self.has_call() => self.other(type_name),
            // The same for a decision about something that is no call. A decision without any call can stay.
            "function_approval_response"
                if self.0.contains_key("function_call") && !self.has_call() =>
            {
                self.other(type_name)
            }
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
                id: self.take("id")?,
                consent_link: self.text("consent_link")?,
            }),
            _ => return self.hosted_kind(type_name),
        })
    }

    fn hosted_kind(&mut self, type_name: String) -> Result<ContentKind> {
        Ok(match type_name.as_str() {
            "code_interpreter_tool_call" => ContentKind::CodeInterpreterCall(CodeInterpreterCall {
                call_id: self.take("call_id")?,
                inputs: self.contents("inputs")?,
                status: self.take("status")?,
            }),
            "code_interpreter_tool_result" => {
                ContentKind::CodeInterpreterResult(CodeInterpreterResult {
                    call_id: self.take("call_id")?,
                    outputs: self.contents("outputs")?,
                    status: self.take("status")?,
                })
            }
            "image_generation_tool_call" => ContentKind::ImageGenerationCall(ImageGenerationCall {
                image_id: self.take("image_id")?,
            }),
            "image_generation_tool_result" => {
                ContentKind::ImageGenerationResult(ImageGenerationResult {
                    image_id: self.take("image_id")?,
                    outputs: self.image_outputs(),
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
                output: self.tool_output(),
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
                items: self.contents("items")?,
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
                outputs: self.contents("outputs")?,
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
            _ => self.other(type_name),
        })
    }

    fn has_call(&self) -> bool {
        let call = self.0.get("function_call").and_then(Value::as_object);
        let type_name = call.and_then(|call| call.get("type")?.as_str());
        type_name.is_some_and(|name| !name.is_empty())
    }

    fn other(&mut self, type_name: String) -> ContentKind {
        let fields = std::mem::take(&mut self.0);
        ContentKind::Other(OtherContent { type_name, fields })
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
    ///
    /// This runs before all fields with `null` go away, because `hosted` must not be `null`.
    fn infer_hosted(&mut self) -> Result<()> {
        let properties = self.0.get("additional_properties");
        let label = properties
            .and_then(|properties| properties.get("server_label"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let is_named = label.as_ref().is_some_and(|label| !label.is_empty());
        match self.0.get("hosted") {
            None => {
                if is_named {
                    tracing::warn!(
                        "a function call has no `hosted`; the legacy property `server_label` says that the provider runs it"
                    );
                }
                self.0.insert("hosted".to_owned(), Value::from(is_named));
            }
            Some(Value::Bool(_)) => {}
            Some(_) => return Err(wrong("hosted", "true or false")),
        }
        let Some(label) = label else {
            return Ok(());
        };
        match self.0.get("server_name") {
            None | Some(Value::Null) => {
                if is_named {
                    self.0.insert("server_name".to_owned(), Value::from(label));
                }
                Ok(())
            }
            Some(name) if *name == label => Ok(()),
            Some(_) => {
                let message = "The server_name of a function call conflicts with its server_label.";
                Err(Error::new(ErrorKind::InvalidValue, message))
            }
        }
    }

    fn function_call(&mut self) -> Result<FunctionCall> {
        Ok(FunctionCall {
            call_id: self.text("call_id")?,
            name: self.text("name")?,
            arguments: self.take("arguments")?,
            exception: self.take("exception")?,
            informational_only: self.flag("informational_only")?,
            server_name: self.take("server_name")?,
            status: self.take("status")?,
            hosted: self.flag("hosted")?,
            id: self.take("id")?,
        })
    }

    /// The images of a provider: contents, or JSON of the provider.
    fn image_outputs(&mut self) -> Option<ToolOutput> {
        Some(match self.0.remove("outputs")? {
            Value::Array(items) => ToolOutput::List(items.into_iter().map(read_image).collect()),
            other => read_output(other),
        })
    }

    /// The output of a tool can be any JSON. Only in a list, an object can be a content.
    fn tool_output(&mut self) -> Option<ToolOutput> {
        Some(match self.0.remove("output")? {
            Value::Array(items) => ToolOutput::List(items.into_iter().map(read_output).collect()),
            other => ToolOutput::Json(other),
        })
    }
}

fn known_content(value: &Value) -> Option<Content> {
    // Most JSON of tools has no type. It can be large, so the copy waits for this check.
    value.get("type")?.as_str()?;
    let content = Content::from_json(value.as_object()?.clone()).ok()?;
    let is_known = !matches!(content.kind, ContentKind::Other(_)) && content.unknown.is_empty();
    is_known.then_some(content)
}

/// In a list of images, each object that has the form of a content is one.
fn read_image(value: Value) -> ToolOutput {
    known_content(&value).map_or(ToolOutput::Json(value), ToolOutput::from)
}

/// JSON of a tool can look like a content. It is one only when nothing gets lost: writing the content must give the same
/// object, with or without its `null` fields.
fn read_output(value: Value) -> ToolOutput {
    let is_same = |content: &Content| {
        let Value::Object(object) = &value else {
            return false;
        };
        content.to_json() == *object
            || (object.values().any(Value::is_null) && content.to_json_with_nulls() == *object)
    };
    match known_content(&value).filter(is_same) {
        Some(content) => content.into(),
        None => ToolOutput::Json(value),
    }
}

fn wrong(field: &str, expected: &str) -> Error {
    let message = format!("The field '{field}' of a content must be {expected}.");
    Error::new(ErrorKind::InvalidValue, message)
}
