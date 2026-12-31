//! Blocks of an answer become contents of the framework.

use std::sync::Arc;

use agent_framework_core::types::{
    Annotation, Arguments, CodeInterpreterCall, Content, ContentKind, FunctionCall, JsonMap,
    Letters, McpCall, MergeMode, OtherContent, Raw, ReasoningContent, spaced_json,
};
use serde_json::Value;

use super::json::{Fields, own_property};
use super::{AnswerContext, citations, results};
use crate::{BLOCK, REASONING_BLOCK};

/// The name of the shell for the model.
const BASH: &str = "bash";

/// The name of the sandbox in a block that looks like a call for the program.
pub(crate) const CODE_TOOL: &str = "code_execution_tool";

/// What a block becomes, and how a stream must join it with its later parts.
pub(super) fn whole(block: Value, context: &AnswerContext) -> Content {
    let mut content = match block.kind() {
        "text" => text_block(&block),
        "tool_use" | "server_tool_use" | "mcp_tool_use" => call(&block, context),
        "mcp_tool_result" => results::mcp(&block),
        "web_search_tool_result" | "web_fetch_tool_result" => results::web(&block),
        "code_execution_tool_result" => results::code(&block),
        "bash_code_execution_tool_result" => results::bash(&block),
        "text_editor_code_execution_tool_result" => results::editor(&block),
        "thinking" => thinking(&block),
        "redacted_thinking" => redacted(&block),
        _ => return unknown(block),
    };
    content.raw = raw(block);
    content
}

/// How the start of a block joins the parts that come after it. `None`: it stands alone.
pub(super) fn merge_mode(content: &Content) -> Option<MergeMode> {
    match &content.kind {
        ContentKind::CodeInterpreterResult(_) => Some(MergeMode::Replace),
        // A hidden thought is complete at once.
        ContentKind::Reasoning(body) if body.text.is_none() => Some(MergeMode::Replace),
        ContentKind::Text(_)
        | ContentKind::Reasoning(_)
        | ContentKind::FunctionCall(_)
        | ContentKind::CodeInterpreterCall(_) => Some(MergeMode::Append),
        _ => None,
    }
}

pub(super) fn raw(block: Value) -> Raw {
    Raw::shared(Arc::new(block) as _)
}

pub(super) fn text_block(block: &Value) -> Content {
    let text = block.text("text").unwrap_or_default();
    noted(text, citations::of(block))
}

/// A text and where it comes from.
pub(super) fn noted(text: &str, notes: Option<Vec<Annotation>>) -> Content {
    let mut content = Content::text(text);
    content.annotations = notes;
    content
}

fn call(block: &Value, context: &AnswerContext) -> Content {
    let name = block.text("name").unwrap_or_default();
    let call_id = block.text("id").unwrap_or_default().to_owned();
    let input = block.field("input");
    let is_server = block.kind() == "server_tool_use";
    if block.kind() == "mcp_tool_use" {
        return Content::from(McpCall {
            call_id,
            arguments: arguments(input),
            tool_name: name.to_owned(),
            server_name: block.text("server_name").map(str::to_owned),
        });
    }
    // The service runs its sandbox as a `server_tool_use`. In a `tool_use`, only one name means the sandbox, and only when the program
    // has no tool with this name. Any other name belongs to a tool of the program.
    let is_sandbox = if is_server {
        name.contains("code_execution")
    } else {
        name == CODE_TOOL && !context.has_code_tool
    };
    if is_sandbox {
        return code_call(call_id, input);
    }
    let shell = context.local_shell.as_deref();
    let shell = shell.filter(|_| name == BASH && !is_server);
    let mut content = Content::from(FunctionCall {
        call_id,
        name: shell.unwrap_or(name).to_owned(),
        arguments: arguments(input),
        informational_only: is_server,
        hosted: is_server,
        ..FunctionCall::default()
    });
    if is_server {
        content.additional_properties = results::server_block(block, false);
    }
    content
}

/// A call of the code sandbox with its input as a text.
pub(super) fn code_call(call_id: String, input: Option<&Value>) -> Content {
    let input = input.map(|input| match input {
        Value::String(text) => text.clone(),
        other => spaced_json(other, Letters::Unicode, false),
    });
    Content::from(CodeInterpreterCall {
        call_id: Some(call_id),
        inputs: Some(input.into_iter().map(Content::text).collect()),
        status: None,
    })
}

fn arguments(input: Option<&Value>) -> Option<Arguments> {
    Some(match input? {
        Value::Object(map) => Arguments::Map(map.clone()),
        Value::String(text) => Arguments::Text(text.clone()),
        other => Arguments::Text(other.to_string()),
    })
}

fn thinking(block: &Value) -> Content {
    reasoning(
        "thinking",
        Some(block.text("thinking").unwrap_or_default().to_owned()),
        // The start of a block in a stream has an empty signature.
        block.name("signature"),
    )
}

fn redacted(block: &Value) -> Content {
    reasoning("redacted_thinking", None, block.name("data"))
}

/// The service has no id for a thought. Without one, two thoughts would become one, and each has its own signature.
fn reasoning(kind: &str, text: Option<String>, protected_data: Option<String>) -> Content {
    let mut content = Content::from(ReasoningContent {
        id: Some(format!("reasoning-{}", uuid::Uuid::new_v4().simple())),
        text,
        protected_data,
        status: None,
    });
    content.additional_properties = own_property(REASONING_BLOCK, kind);
    content
}

/// A block of a type that the framework does not have. It stays in its place, and the service gets it back as it came.
pub(super) fn unknown(block: Value) -> Content {
    tracing::debug!(kind = block.kind(), "a block of an unknown type");
    let mut content = Content::new(ContentKind::Other(OtherContent {
        type_name: block.kind().to_owned(),
        fields: JsonMap::new(),
    }));
    content.additional_properties = own_property(BLOCK, block.clone());
    content.raw = raw(block);
    content
}
