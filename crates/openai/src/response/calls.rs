//! Calls of functions, and calls that the service answers itself.

use std::sync::Arc;

use agent_framework_core::types::{
    ApprovalRequest, CodeInterpreterCall, CodeInterpreterResult, Content, FunctionCall,
    FunctionResult, ImageGenerationCall, ImageGenerationResult, JsonMap, McpCall, McpResult,
    MergeMode, SearchCall, SearchResult, ToolOutput, detect_media_type_of_base64,
};
use serde_json::{Value, json};

use super::json::{Fields, Props, arguments, raw};

fn with(item: &Arc<Value>, content: impl Into<Content>, props: JsonMap) -> Content {
    let mut content = content.into();
    content.additional_properties = props;
    content.raw = raw(item);
    content
}

/// A call of a function of the program.
///
/// `local_shell` is the name of the tool that runs shell commands here. Only a real shell item may start it, so a plain call with
/// its name never runs.
pub(super) fn function_call(item: &Arc<Value>, local_shell: Option<&str>) -> Content {
    let name = item.text("name").unwrap_or_default();
    let call = FunctionCall {
        call_id: item.text("call_id").unwrap_or_default().to_owned(),
        name: name.to_owned(),
        arguments: arguments(item.field("arguments")),
        informational_only: local_shell == Some(name),
        status: item.status(),
        ..FunctionCall::default()
    };
    let props = Props::default()
        .ours("item_id", item.text("id"))
        .ours("namespace", item.text("namespace"))
        .flat("fc_id", item.text("id"))
        .flat("status", item.text("status"));
    with(item, call, props.build())
}

/// A call whose tool the service runs: a custom tool, or the search for tools. The program only sees it.
pub(super) fn hosted_call(item: &Arc<Value>) -> Content {
    let is_search = item.kind() == "tool_search_call";
    let call_id = item.filled("call_id");
    let (name, input) = if is_search {
        ("tool_search", "arguments")
    } else {
        (item.text("name").unwrap_or_default(), "input")
    };
    let call = FunctionCall {
        call_id: call_id
            .or_else(|| item.text("id").filter(|_| is_search))
            .unwrap_or_default()
            .to_owned(),
        name: name.to_owned(),
        arguments: arguments(item.field(input)),
        informational_only: true,
        hosted: true,
        status: item.status(),
        ..FunctionCall::default()
    };
    let mut props = Props::default()
        .both("item_type", item.kind())
        .both("item_id", item.filled("id"));
    let more: &[&str] = if is_search {
        &["execution", "created_by"]
    } else {
        &["namespace"]
    };
    for key in more {
        props = props.both(key, item.filled(key));
    }
    with(item, call, props.build())
}

/// The tools that the service found. `call_id` is the call that it belongs to.
///
/// The next request must have these tools exactly as they came, when the service does not keep the conversation.
pub(super) fn found_tools(item: &Arc<Value>, call_id: String) -> Content {
    let result = FunctionResult {
        call_id,
        result: item.field("tools").cloned(),
        status: item.status(),
        ..FunctionResult::default()
    };
    let props = Props::default()
        .both("item_type", item.kind())
        .both("item_id", item.filled("id"))
        .both("execution", item.filled("execution"))
        .both("created_by", item.filled("created_by"));
    with(item, result, props.build())
}

/// The service asks if it may call a tool of an MCP server.
pub(super) fn approval_request(item: &Arc<Value>) -> Content {
    let id = item.text("id").unwrap_or_default();
    let server = item.text("server_label");
    let call = FunctionCall {
        call_id: id.to_owned(),
        name: item.text("name").unwrap_or_default().to_owned(),
        arguments: arguments(item.field("arguments")),
        hosted: true,
        server_name: server.map(str::to_owned),
        ..FunctionCall::default()
    };
    let props = Props::default().flat("server_label", server);
    ApprovalRequest {
        id: id.to_owned(),
        function_call: Box::new(with(item, call, props.build())),
    }
    .into()
}

pub(super) fn mcp_call(item: &Arc<Value>) -> Content {
    let call = McpCall {
        call_id: item.item_or_call_id(),
        arguments: arguments(item.field("arguments")),
        tool_name: item.text("name").unwrap_or_default().to_owned(),
        server_name: item.text("server_label").map(str::to_owned),
    };
    with(item, call, JsonMap::new())
}

/// The result of an MCP tool. It has no output when the tool failed or gave none; the item in the raw value has the error.
pub(super) fn mcp_result(item: &Arc<Value>) -> Content {
    let output = item.text("output").map(Content::text);
    let result = McpResult {
        call_id: item.item_or_call_id(),
        output: output.map(|text| vec![text].into()),
    };
    with(item, result, JsonMap::new())
}

fn search_name(item: &Value) -> String {
    let is_web = item.kind() == "web_search_call";
    let name = if is_web { "web_search" } else { "file_search" };
    name.to_owned()
}

pub(super) fn search_call(item: &Arc<Value>) -> Content {
    let tool_name = search_name(item);
    let asked = if tool_name == "web_search" {
        arguments(item.field("action"))
    } else {
        arguments(Some(&json!({"queries": item.list("queries")})))
    };
    let call = SearchCall {
        call_id: item.item_or_call_id(),
        tool_name,
        arguments: asked,
        status: item.status(),
    };
    with(item, call, JsonMap::new())
}

pub(super) fn search_result(item: &Arc<Value>) -> Content {
    let tool_name = search_name(item);
    let mut props = Props::default();
    let result = if tool_name == "web_search" {
        json!({"action": item.field("action")})
    } else {
        props = props.ours("search_queries", item.field("queries").cloned());
        json!({"results": item.field("results")})
    };
    let result = SearchResult {
        call_id: item.item_or_call_id(),
        tool_name,
        result: Some(result),
        items: None,
        status: item.status(),
    };
    with(item, result, props.build())
}

/// The code that the service ran, and what came out. `mode` is there in a stream only.
pub(super) fn code_interpreter(item: &Arc<Value>, mode: Option<MergeMode>) -> Vec<Content> {
    let call_id = item.name("call_id").or_else(|| item.name("id"));
    let set_mode = |mut content: Content| {
        content.merge_mode = mode;
        content
    };
    let outputs = item.list("outputs").iter();
    let outputs = outputs.filter_map(|output| match output.kind() {
        "logs" => Some(Content::text(output.text("logs").unwrap_or_default())),
        "image" => Content::uri(output.text("url").unwrap_or_default(), Some("image")).ok(),
        _ => None,
    });
    let result = CodeInterpreterResult {
        call_id: call_id.clone(),
        outputs: Some(outputs.collect()),
        status: item.status(),
    };
    let result = set_mode(with(item, result, JsonMap::new()));
    let code = item.filled("code").map(|code| {
        let call = CodeInterpreterCall {
            call_id,
            inputs: Some(vec![set_mode(Content::text(code))]),
            status: item.status(),
        };
        set_mode(with(item, call, JsonMap::new()))
    });
    code.into_iter().chain([result]).collect()
}

/// A part of the code while the model writes it.
pub(super) fn code_part(event: &Value, code: String, mode: MergeMode) -> Content {
    let mut call_id = ["call_id", "id", "item_id"].into_iter();
    let props = Props::default()
        .both("output_index", event.number("output_index"))
        .both("sequence_number", event.number("sequence_number"))
        .both("item_id", event.text("item_id"))
        .build();
    let mut input = Content::text(code).with_merge_mode(mode);
    input.additional_properties.clone_from(&props);
    let mut call = Content::from(CodeInterpreterCall {
        call_id: call_id.find_map(|key| event.name(key)),
        inputs: Some(vec![input]),
        status: None,
    });
    call.additional_properties = props;
    call.with_merge_mode(mode)
}

/// An image that the service made.
pub(super) fn image_generation(item: &Arc<Value>) -> [Content; 2] {
    let image = item.text("result").and_then(image);
    image_pair(item.name("id"), image).map(|content| with(item, content, JsonMap::new()))
}

/// An image before it is ready.
pub(super) fn partial_image(event: &Value) -> [Content; 2] {
    let image = event
        .text("partial_image_b64")
        .and_then(image)
        .map(|image| {
            image
                .with_property("partial_image_index", event.number("partial_image_index"))
                .with_property("is_partial_image", true)
        });
    image_pair(event.name("item_id"), image)
}

fn image_pair(image_id: Option<String>, image: Option<Content>) -> [Content; 2] {
    let outputs = image.map(ToolOutput::from);
    [
        ImageGenerationCall {
            image_id: image_id.clone(),
        }
        .into(),
        ImageGenerationResult { image_id, outputs }.into(),
    ]
}

fn image(base64: &str) -> Option<Content> {
    let known = detect_media_type_of_base64(base64).ok().flatten();
    let media_type = known.unwrap_or("image/png");
    Content::uri(format!("data:{media_type};base64,{base64}"), None).ok()
}
