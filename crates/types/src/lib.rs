//! The data of Agent Framework for Rust: messages, contents, answers, streamed updates, usage and errors.
//!
//! The JSON form is the one of Microsoft Agent Framework for Python. Both can read what the other one saved.

mod annotation;
mod content;
mod data_uri;
mod error;
mod join;
mod json_text;
mod media_type;
mod message;
mod open;
mod place;
mod progress;
mod props;
mod raw;
mod response;
mod service_facts;
mod shown;
mod type_name;
mod update;
mod usage;

pub use annotation::{Annotation, CoordinateSpace};
pub use content::{
    ApprovalRequest, ApprovalResponse, Arguments, CodeInterpreterCall, CodeInterpreterResult,
    ComputerCall, ComputerResult, ConsentRequest, Content, ContentKind, ErrorContent, FunctionCall,
    FunctionResult, HostedFile, HostedVectorStore, ImageGenerationCall, ImageGenerationResult,
    McpCall, McpResult, MediaContent, MergeMode, OpenCalls, OtherContent, ReasoningContent,
    SET_BY_THE_PROGRAM, SafetyCheck, SearchCall, SearchResult, ShellCall, ShellOutput, ShellResult,
    TextContent, ToolOutput, UsageContent, shown_arguments, without_additional_properties,
};
pub use data_uri::DataUri;
pub use error::{Error, ErrorKind, Result};
pub use join::{
    AgentResponseJoiner, ChatResponseJoiner, CumulativeUsageProjector, prepend_instructions,
};
pub use json_text::{Letters, canonical_json, spaced_json};
pub use media_type::{
    detect_media_type, detect_media_type_of_base64, detect_media_type_of_data_uri,
};
pub use message::Message;
pub use open::{FinishReason, Phase, Role};
pub use place::{TextPlace, TextState};
pub use progress::ToolProgress;
pub use props::{JsonMap, TOOL_DEFINITIONS, get_property, merge_properties, with_property};
pub use raw::Raw;
pub use response::{AgentResponse, ChatResponse, ContinuationToken, OperationState};
pub use service_facts::ServiceFacts;
pub use shown::ShownUri;
pub use update::{AgentResponseUpdate, ChatResponseUpdate};
pub use usage::UsageDetails;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
