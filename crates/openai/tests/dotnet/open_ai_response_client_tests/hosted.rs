//! Calls that the service makes itself.

use agent_framework_core::types::{Content, ContentKind, Message, Role};
use agent_framework_core::{ChatOptions, ChatRequest, Tool};
use agent_framework_openai::request::{HostedMcpServer, McpApproval};
use serde_json::{Value, json};

use super::events::{about, answer, at, completed, contents, message, stream, whole};
use crate::answers::set;
use crate::requests::{hello, map, with_tools};

const ID: &str = "resp_001";

fn wiki(approval: Option<McpApproval>) -> Tool {
    let server = HostedMcpServer {
        name: "deepwiki".to_owned(),
        url: "https://mcp.example.com/mcp".to_owned(),
        approval,
        ..HostedMcpServer::default()
    };
    server.into()
}

fn mcp_call(id: &str, name: &str, arguments: &Value, output: &str) -> Value {
    json!({
        "id": id,
        "type": "mcp_call",
        "approval_request_id": null,
        "arguments": arguments.to_string(),
        "error": null,
        "name": name,
        "output": output,
        "server_label": "deepwiki",
    })
}

/// Checks the call and its result.
fn is_call(pair: &[Content], id: &str, name: &str, arguments: &Value, output: &str) {
    let [call, result] = pair else {
        panic!("{pair:?}")
    };
    let ContentKind::McpCall(call) = &call.kind else {
        panic!("{call:?}")
    };
    assert_eq!((&*call.call_id, &*call.tool_name), (id, name));
    assert_eq!(call.server_name.as_deref(), Some("deepwiki"));
    let read = serde_json::to_value(call.arguments.as_ref().unwrap()).unwrap();
    // The arguments can stay the text that the model wrote.
    let read = match &read {
        Value::String(text) => serde_json::from_str(text).unwrap(),
        _ => read,
    };
    assert_eq!(read, *arguments);
    let json = Value::Object(result.to_json());
    assert_eq!(json["type"], "mcp_server_tool_result");
    assert_eq!(json["call_id"], id);
    assert!(json["output"].to_string().contains(output), "{json}");
}

#[test]
fn mcp_tool_call_approval_not_required_non_streaming() {
    let first = json!({"repoName": "dotnet/extensions"});
    let second = json!({"repoName": "dotnet/extensions", "question": "Where is it?"});
    let list = json!({
        "id": "mcpl_1",
        "type": "mcp_list_tools",
        "server_label": "deepwiki",
        "tools": [{"name": "ask_question", "input_schema": {"type": "object"}}],
    });
    let (_, text) = message("msg_1", 0, &["It is there."]);
    let output = json!([
        list,
        mcp_call("mcp_1", "read_wiki_structure", &first, "Available pages"),
        mcp_call("mcp_2", "ask_question", &second, "The file is there"),
        text,
    ]);
    let request = hello(with_tools(vec![wiki(Some(McpApproval::Never))]));
    let (body, read) = whole(&answer(ID, "completed", output), request);
    let tool = json!({
        "type": "mcp",
        "server_label": "deepwiki",
        "server_url": "https://mcp.example.com/mcp",
        "require_approval": "never",
    });
    assert_eq!(body["tools"], json!([tool]));

    let contents = contents(&read);
    // The list of the tools says nothing to a reader. At most it is there as an item that nobody knows.
    let known = |content: &&Content| !matches!(content.kind, ContentKind::Other(_));
    let contents: Vec<_> = contents.iter().filter(known).cloned().collect();
    assert_eq!(contents.len(), 5);
    is_call(
        &contents[0..2],
        "mcp_1",
        "read_wiki_structure",
        &first,
        "Available pages",
    );
    is_call(
        &contents[2..4],
        "mcp_2",
        "ask_question",
        &second,
        "The file is there",
    );
    assert_eq!(read.text(), "It is there.");
}

#[test]
fn mcp_tool_call_approval_required_non_streaming() {
    let arguments = json!({"repoName": "dotnet/extensions"});
    let asked = json!({
        "id": "mcpr_1",
        "type": "mcp_approval_request",
        "arguments": arguments.to_string(),
        "name": "ask_question",
        "server_label": "deepwiki",
    });
    let options = with_tools(vec![wiki(None)]);
    let first = answer(ID, "completed", json!([asked]));
    let (body, read) = whole(&first, hello(options.clone()));
    assert_eq!(body["tools"][0].get("require_approval"), None);
    let [question] = contents(&read) else {
        panic!("{read:?}")
    };
    let decision = question.to_approval_response(true).unwrap();

    let called = mcp_call("mcp_1", "ask_question", &arguments, "The file is there");
    let (_, text) = message("msg_1", 0, &["It is there."]);
    let second = answer("resp_002", "completed", json!([called, text]));
    for role in [Role::USER, Role::TOOL] {
        let options = ChatOptions {
            conversation_id: read.conversation_id.clone(),
            ..options.clone()
        };
        let decision = Message::new(role, vec![decision.clone()]);
        let (body, read) = whole(&second, ChatRequest::new(vec![decision], options));
        assert_eq!(body["previous_response_id"], ID);
        let item = json!({
            "type": "mcp_approval_response",
            "approval_request_id": "mcpr_1",
            "approve": true,
        });
        assert_eq!(body["input"], json!([item]));
        assert_eq!(read.response_id.as_deref(), Some("resp_002"));
        let contents = contents(&read);
        assert_eq!(contents.len(), 3);
        is_call(
            &contents[..2],
            "mcp_1",
            "ask_question",
            &arguments,
            "The file is there",
        );
        assert_eq!(read.text(), "It is there.");
    }
}

/// The service sends the arguments three times, and the result two times.
#[test]
fn streaming_response_with_function_call_output_yields_function_result_content() {
    const ARGUMENTS: &str = r#"{"city":"Paris"}"#;
    const TEXT: &str = "It's 25\u{b0}C and sunny in Paris.";
    let call = |arguments: &str| {
        json!({
            "type": "function_call",
            "id": "fc_001",
            "call_id": "call_123",
            "name": "get_weather",
            "arguments": arguments,
        })
    };
    let result = json!({
        "type": "function_call_output",
        "id": "fc_output_001",
        "call_id": "call_123",
        "output": "25\u{b0}C and sunny",
    });
    let mut events = vec![
        about("created", answer(ID, "in_progress", json!([]))),
        about("in_progress", answer(ID, "in_progress", json!([]))),
        at("output_item.added", 0, json!({"item": call("")})),
        at(
            "function_call_arguments.delta",
            0,
            json!({"item_id": "fc_001", "delta": ARGUMENTS}),
        ),
        at(
            "function_call_arguments.done",
            0,
            json!({"item_id": "fc_001", "arguments": ARGUMENTS}),
        ),
        at("output_item.done", 0, json!({"item": call(ARGUMENTS)})),
        at("output_item.added", 1, json!({"item": result})),
        at("output_item.done", 1, json!({"item": result})),
    ];
    let (letters, item) = message("msg_001", 2, &[TEXT]);
    events.extend(letters);
    let output = json!([call(ARGUMENTS), result, item]);
    events.push(completed(ID, output, [10, 15]));

    let seen = stream(&events, hello(ChatOptions::default()));
    let read = seen.answer();
    assert_eq!(read.messages.len(), 1);
    let [call, result, text] = contents(read) else {
        panic!("{read:?}")
    };
    let call = call.as_function_call().unwrap();
    assert_eq!((&*call.call_id, &*call.name), ("call_123", "get_weather"));
    let arguments = serde_json::to_value(&call.arguments).unwrap();
    assert_eq!(arguments, ARGUMENTS);
    let result = result.as_function_result().unwrap();
    assert_eq!(result.call_id, "call_123");
    assert_eq!(result.result, Some(json!("25\u{b0}C and sunny")));
    assert_eq!(text.as_text(), Some(TEXT));
}

/// Python knows no content for these two items. So each one keeps its place and its data, and goes back as it came.
#[test]
fn apply_patch_tool_non_streaming() {
    let call = json!({
        "type": "apply_patch_call",
        "id": "ap_001",
        "call_id": "call_patch_001",
        "status": "completed",
        "patch": "*** hello.txt\n+++ hello.txt\n@@ -0,0 +1 @@\n+Hello World",
    });
    let mut result = json!({"type": "apply_patch_call_output", "id": "apo_001"});
    set(
        &mut result,
        json!({"call_id": "call_patch_001", "output": "Applied patch successfully."}),
    );
    let tool = Tool::service(map(json!({"type": "apply_patch"})));
    let output = json!([call, result]);
    let request = hello(with_tools(vec![tool]));
    let (body, read) = whole(&answer(ID, "completed", output), request);
    assert_eq!(body["tools"], json!([{"type": "apply_patch"}]));

    let contents = contents(&read);
    assert_eq!(contents.len(), 2);
    for (content, item) in contents.iter().zip([call, result]) {
        assert_eq!(content.type_name(), item["type"]);
        assert_eq!(content.additional_properties["openai"]["item"], item);
    }
    let history = [Message::user("Hello"), read.messages[0].clone()];
    let input = crate::requests::stateless(&history);
    assert_eq!(input[1]["call_id"], "call_patch_001");
    assert_eq!(input[2]["output"], "Applied patch successfully.");
}
