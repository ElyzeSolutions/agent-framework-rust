//! One part of a message.

mod build;
mod call;
mod computer;
mod copy;
mod hosted;
mod media;
mod pairs;
mod read;
mod shown;
mod text;
mod write;

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use call::{ApprovalRequest, ApprovalResponse, Arguments, FunctionCall, FunctionResult};
pub use computer::{ComputerCall, ComputerResult, SafetyCheck};
pub use hosted::{
    CodeInterpreterCall, CodeInterpreterResult, ImageGenerationCall, ImageGenerationResult,
    McpCall, McpResult, SearchCall, SearchResult, ShellCall, ShellOutput, ShellResult, ToolOutput,
};
pub use media::{HostedFile, HostedVectorStore, MediaContent};
pub use pairs::OpenCalls;
pub(crate) use read::read_contents;
pub use shown::{SET_BY_THE_PROGRAM, shown_arguments};
pub use text::{ConsentRequest, ErrorContent, ReasoningContent, TextContent};
pub use write::without_additional_properties;

use crate::{Annotation, JsonMap, Raw, UsageDetails};

/// How a part of a stream joins the parts before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMode {
    /// Add this part at the end.
    Append,
    /// This part takes the place of the parts before it.
    Replace,
}

/// One part of a message: what it is, and the fields that all parts share.
#[derive(Clone, PartialEq)]
pub struct Content {
    /// What this part is.
    pub kind: ContentKind,
    /// Notes, for example citations. No list and an empty list are different values.
    pub annotations: Option<Vec<Annotation>>,
    /// JSON that the framework carries and does not read, except its own keys.
    pub additional_properties: JsonMap,
    /// A person or the host must answer this part.
    pub user_input_request: bool,
    /// How this part joins the parts before it. Only a streamed part has it.
    pub merge_mode: Option<MergeMode>,
    /// What the provider gave. It is not in JSON.
    pub raw: Raw,
    /// Fields in JSON that this version does not know for this type. They are written again.
    pub(crate) unknown: JsonMap,
}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            kind,
            annotations,
            additional_properties,
            user_input_request,
            merge_mode,
            raw,
            unknown,
        } = self;
        f.debug_struct("Content")
            .field("kind", kind)
            .field("annotations", annotations)
            .field("additional_properties", additional_properties)
            .field("user_input_request", user_input_request)
            .field("merge_mode", merge_mode)
            .field("raw", raw)
            .field("unknown", &write::WithoutErrors(unknown))
            .finish()
    }
}

/// What a part of a message is.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum ContentKind {
    /// `text`
    Text(TextContent),
    /// `text_reasoning`
    Reasoning(ReasoningContent),
    /// `data`: a file inside the message.
    Data(MediaContent),
    /// `uri`: a file on a server.
    Uri(MediaContent),
    /// `error`
    Error(ErrorContent),
    /// `function_call`
    FunctionCall(FunctionCall),
    /// `function_result`
    FunctionResult(FunctionResult),
    /// `usage`
    Usage(UsageContent),
    /// `hosted_file`
    HostedFile(HostedFile),
    /// `hosted_vector_store`
    HostedVectorStore(HostedVectorStore),
    /// `code_interpreter_tool_call`
    CodeInterpreterCall(CodeInterpreterCall),
    /// `code_interpreter_tool_result`
    CodeInterpreterResult(CodeInterpreterResult),
    /// `image_generation_tool_call`
    ImageGenerationCall(ImageGenerationCall),
    /// `image_generation_tool_result`
    ImageGenerationResult(ImageGenerationResult),
    /// `mcp_server_tool_call`
    McpCall(McpCall),
    /// `mcp_server_tool_result`
    McpResult(McpResult),
    /// `search_tool_call`
    SearchCall(SearchCall),
    /// `search_tool_result`
    SearchResult(SearchResult),
    /// `shell_tool_call`
    ShellCall(ShellCall),
    /// `shell_tool_result`
    ShellResult(ShellResult),
    /// `shell_command_output`
    ShellOutput(ShellOutput),
    /// `computer_tool_call`
    ComputerCall(ComputerCall),
    /// `computer_tool_result`
    ComputerResult(ComputerResult),
    /// `function_approval_request`
    ApprovalRequest(ApprovalRequest),
    /// `function_approval_response`
    ApprovalResponse(ApprovalResponse),
    /// `oauth_consent_request`
    ConsentRequest(ConsentRequest),
    /// A type that this version does not know. It is written again as it came.
    Other(OtherContent),
}

/// Token counts as a part of a stream.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UsageContent {
    /// The counts.
    pub usage_details: UsageDetails,
}

/// A part with a type that this version does not know.
#[derive(Clone, Default, PartialEq, Serialize)]
pub struct OtherContent {
    /// The name of the type.
    #[serde(skip)]
    pub type_name: String,
    /// All its fields, without the ones that [`Content`] has.
    #[serde(flatten, serialize_with = "write::without_errors")]
    pub fields: JsonMap,
}

impl fmt::Debug for OtherContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { type_name, fields } = self;
        f.debug_struct("OtherContent")
            .field("type_name", type_name)
            .field("fields", &write::WithoutErrors(fields))
            .finish()
    }
}

macro_rules! kinds {
    ($($kind:ident = $name:literal,)*) => {
        impl ContentKind {
            /// The name of the type in JSON.
            #[must_use]
            pub fn type_name(&self) -> &str {
                match self {
                    $(Self::$kind(_) => $name,)*
                    Self::Other(other) => &other.type_name,
                }
            }
        }
    };
}

kinds! {
    Text = "text",
    Reasoning = "text_reasoning",
    Data = "data",
    Uri = "uri",
    Error = "error",
    FunctionCall = "function_call",
    FunctionResult = "function_result",
    Usage = "usage",
    HostedFile = "hosted_file",
    HostedVectorStore = "hosted_vector_store",
    CodeInterpreterCall = "code_interpreter_tool_call",
    CodeInterpreterResult = "code_interpreter_tool_result",
    ImageGenerationCall = "image_generation_tool_call",
    ImageGenerationResult = "image_generation_tool_result",
    McpCall = "mcp_server_tool_call",
    McpResult = "mcp_server_tool_result",
    SearchCall = "search_tool_call",
    SearchResult = "search_tool_result",
    ShellCall = "shell_tool_call",
    ShellResult = "shell_tool_result",
    ShellOutput = "shell_command_output",
    ComputerCall = "computer_tool_call",
    ComputerResult = "computer_tool_result",
    ApprovalRequest = "function_approval_request",
    ApprovalResponse = "function_approval_response",
    ConsentRequest = "oauth_consent_request",
}

impl ContentKind {
    /// True for a type that arrives in parts, which join into one content.
    #[must_use]
    pub const fn can_join(&self) -> bool {
        matches!(
            self,
            Self::Text(_)
                | Self::Reasoning(_)
                | Self::FunctionCall(_)
                | Self::Usage(_)
                | Self::CodeInterpreterCall(_)
                | Self::CodeInterpreterResult(_)
        )
    }
}

macro_rules! from_kind {
    ($($kind:ident($body:ty) $(as $read:ident, $write:ident)?;)*) => {
        $(
            impl From<$body> for Content {
                fn from(body: $body) -> Self {
                    Self::new(ContentKind::$kind(body))
                }
            }
        )*
        impl Content {
            $($(
                #[doc = concat!("The [`", stringify!($body), "`] in this part.")]
                #[must_use]
                pub fn $read(&self) -> Option<&$body> {
                    if let ContentKind::$kind(body) = &self.kind { Some(body) } else { None }
                }

                #[doc = concat!("The [`", stringify!($body), "`] in this part, to change it.")]
                pub fn $write(&mut self) -> Option<&mut $body> {
                    if let ContentKind::$kind(body) = &mut self.kind { Some(body) } else { None }
                }
            )?)*
        }
    };
}

from_kind! {
    Text(TextContent) as as_text_content, as_text_content_mut;
    Reasoning(ReasoningContent) as as_reasoning, as_reasoning_mut;
    Error(ErrorContent) as as_error, as_error_mut;
    FunctionCall(FunctionCall) as as_function_call, as_function_call_mut;
    FunctionResult(FunctionResult) as as_function_result, as_function_result_mut;
    Usage(UsageContent);
    HostedFile(HostedFile);
    HostedVectorStore(HostedVectorStore);
    CodeInterpreterCall(CodeInterpreterCall);
    CodeInterpreterResult(CodeInterpreterResult);
    ImageGenerationCall(ImageGenerationCall);
    ImageGenerationResult(ImageGenerationResult);
    McpCall(McpCall);
    McpResult(McpResult);
    SearchCall(SearchCall);
    SearchResult(SearchResult);
    ShellCall(ShellCall);
    ShellResult(ShellResult);
    ShellOutput(ShellOutput);
    ComputerCall(ComputerCall) as as_computer_call, as_computer_call_mut;
    ComputerResult(ComputerResult) as as_computer_result, as_computer_result_mut;
    ApprovalRequest(ApprovalRequest) as as_approval_request, as_approval_request_mut;
    ApprovalResponse(ApprovalResponse) as as_approval_response, as_approval_response_mut;
    ConsentRequest(ConsentRequest);
    Other(OtherContent);
}

impl From<&str> for Content {
    fn from(text: &str) -> Self {
        Self::text(text)
    }
}

impl From<String> for Content {
    fn from(text: String) -> Self {
        Self::text(text)
    }
}

impl Content {
    /// A part of this kind, without properties.
    #[must_use]
    pub fn new(kind: ContentKind) -> Self {
        let user_input_request = matches!(
            kind,
            ContentKind::ApprovalRequest(_)
                | ContentKind::ComputerCall(_)
                | ContentKind::ConsentRequest(_)
        );
        Self {
            kind,
            annotations: None,
            additional_properties: JsonMap::new(),
            user_input_request,
            merge_mode: None,
            raw: Raw::default(),
            unknown: JsonMap::new(),
        }
    }

    /// Text.
    pub fn text(text: impl Into<String>) -> Self {
        TextContent { text: text.into() }.into()
    }

    /// Reasoning with a text.
    pub fn reasoning(text: impl Into<String>) -> Self {
        let text = Some(text.into());
        ReasoningContent {
            text,
            ..ReasoningContent::default()
        }
        .into()
    }

    /// A failure as a part of the conversation.
    pub fn error(message: impl Into<String>) -> Self {
        let message = Some(message.into());
        ErrorContent {
            message,
            ..ErrorContent::default()
        }
        .into()
    }

    /// A call of a local function.
    pub fn function_call(
        call_id: impl Into<String>,
        name: impl Into<String>,
        arguments: impl Into<Arguments>,
    ) -> Self {
        FunctionCall::new(call_id, name, arguments).into()
    }

    /// The answer to a call. A text is one text part.
    pub fn function_result(call_id: impl Into<String>, output: impl Into<ToolOutput>) -> Self {
        FunctionResult::new(call_id, output.into().into_contents()).into()
    }

    /// Token counts.
    #[must_use]
    pub fn usage(usage_details: UsageDetails) -> Self {
        UsageContent { usage_details }.into()
    }

    /// Says how this part of a stream joins the parts before it.
    ///
    /// Only some types can join, see [`ContentKind::can_join`]. For each other type this changes nothing.
    #[must_use]
    pub fn with_merge_mode(mut self, mode: MergeMode) -> Self {
        if self.kind.can_join() {
            self.merge_mode = Some(mode);
        } else {
            tracing::warn!(content = self.type_name(), "this type has no merge mode");
        }
        self
    }

    /// Adds an open property.
    #[must_use]
    pub fn with_property(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.additional_properties.insert(key.into(), value.into());
        self
    }

    /// Adds a note.
    #[must_use]
    pub fn with_annotation(mut self, annotation: Annotation) -> Self {
        self.annotations.get_or_insert_default().push(annotation);
        self
    }

    /// The name of the type in JSON.
    #[must_use]
    pub fn type_name(&self) -> &str {
        self.kind.type_name()
    }

    /// A field of the JSON that this type does not have, for example the `id` of a text that is a question of another agent.
    #[must_use]
    pub fn unknown_field(&self, name: &str) -> Option<&Value> {
        self.unknown.get(name)
    }

    /// The text of a `text` part.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        self.as_text_content().map(|body| body.text.as_str())
    }

    /// The arguments of a call: of a function, a tool of an MCP server or a search.
    #[must_use]
    pub fn arguments(&self) -> Option<&Arguments> {
        match &self.kind {
            ContentKind::FunctionCall(call) => call.arguments.as_ref(),
            ContentKind::McpCall(call) => call.arguments.as_ref(),
            ContentKind::SearchCall(call) => call.arguments.as_ref(),
            _ => None,
        }
    }

    /// True for a call that only tells what happened. Nobody must run it.
    #[must_use]
    pub fn is_informational(&self) -> bool {
        match &self.kind {
            ContentKind::FunctionCall(call) => call.informational_only,
            ContentKind::ComputerCall(call) => call.informational_only,
            ContentKind::McpCall(_) => true,
            _ => false,
        }
    }

    /// The counts of a `usage` part.
    #[must_use]
    pub fn as_usage(&self) -> Option<&UsageDetails> {
        if let ContentKind::Usage(usage) = &self.kind {
            Some(&usage.usage_details)
        } else {
            None
        }
    }
}

/// The text of a text, the message of an error, and for each other type its name.
impl fmt::Display for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            ContentKind::Text(body) => f.write_str(&body.text),
            ContentKind::Error(error) => {
                // An empty code or message says as little as none.
                let message = error.message.as_deref().unwrap_or_default();
                match error.error_code.as_deref().unwrap_or_default() {
                    "" if message.is_empty() => f.write_str("Unknown error"),
                    "" => f.write_str(message),
                    code => write!(f, "Error {code}: {message}"),
                }
            }
            other => write!(f, "Content(type={})", other.type_name()),
        }
    }
}
