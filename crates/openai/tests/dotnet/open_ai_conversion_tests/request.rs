//! Tools and formats as the service gets them.

use agent_framework_core::types::{Content, Message};
use agent_framework_core::{ChatOptions, ChatRequest, JsonSchemaFormat, ResponseFormat, Tool};
use agent_framework_openai::request::{
    CodeInterpreter, FileSearch, HostedMcpServer, ImageGeneration, McpApproval, UserLocation,
    WebSearch, tool_search,
};
use serde_json::{Value, json};

use crate::completions;
use crate::requests::{assistant, body_of, map, one_tool};

#[test]
fn as_open_ai_chat_tool_preserves_extra_top_level_properties_like_defs() {
    let schema = json!({
        "type": "object",
        "properties": {"person": {"$ref": "#/$defs/Person"}},
        "required": ["person"],
        "$defs": {"Person": {"type": "object", "properties": {"name": {"type": "string"}}}},
    });
    let tool = Tool::declaration(
        "test_function_with_defs",
        "A test function with $defs",
        schema.clone(),
    );
    let sent = one_tool(tool);
    assert_eq!(sent["name"], "test_function_with_defs");
    assert_eq!(sent["description"], "A test function with $defs");
    assert_eq!(sent["parameters"]["$defs"], schema["$defs"]);
    assert_eq!(sent["parameters"]["properties"], schema["properties"]);
}

#[test]
fn as_open_ai_chat_tool_produces_valid_instance() {
    let schema = json!({
        "type": "object",
        "properties": {"name": {"type": "string"}},
        "required": ["name"],
    });
    let text = "A test function for conversion";
    let tool = Tool::declaration("test_function", text, schema.clone());
    let sent = completions::tools(vec![tool]);
    let function = json!({"name": "test_function", "description": text, "parameters": schema});
    assert_eq!(sent, [json!({"type": "function", "function": function})]);
}

/// The Chat Completions API gets the schema as the program wrote it.
#[test]
fn as_open_ai_chat_tool_explicit_schema_preserves_object_additional_properties() {
    let schema = json!({
        "type": "object",
        "properties": {"labels": {"type": "object"}},
        "additionalProperties": {"type": "string"},
    });
    let text = "Stores labels and arbitrary string metadata.";
    let sent = completions::tools(vec![Tool::declaration("set_labels", text, schema.clone())]);
    assert_eq!(sent[0]["function"]["name"], "set_labels");
    assert_eq!(sent[0]["function"]["parameters"], schema);
}

/// In .NET the caller can leave `strict` out. Here it is always written, and `false` is the default of the service.
#[test]
fn as_open_ai_chat_response_format_handles_various_formats() {
    let format = |response_format| {
        let options = ChatOptions {
            response_format,
            ..ChatOptions::default()
        };
        let body = completions::body_of(options);
        body.get("response_format").cloned()
    };
    assert_eq!(format(None), None);
    let text = format(Some(ResponseFormat::Text));
    assert_eq!(text, Some(json!({"type": "text"})));
    let object = format(Some(ResponseFormat::JsonObject));
    assert_eq!(object, Some(json!({"type": "json_object"})));
    for strict in [false, true] {
        let schema = json!({"type": "integer"});
        let own = ResponseFormat::JsonSchema(JsonSchemaFormat {
            name: "my_schema".into(),
            schema: schema.clone().into(),
            strict,
            description: Some("A test schema".into()),
        });
        let expected = json!({
            "name": "my_schema",
            "description": "A test schema",
            "schema": schema,
            "strict": strict,
        });
        assert_eq!(
            format(Some(own)),
            Some(json!({"type": "json_schema", "json_schema": expected}))
        );
    }
}

/// .NET puts the texts of a message into a list. Here a text alone is a text, as in Python.
#[test]
fn as_open_ai_chat_messages_produces_expected_output() {
    let call = Content::function_call(
        "callid123",
        "SomeFunction",
        map(json!({"param1": "value1", "param2": 42})),
    );
    let messages = [
        Message::system("You are a helpful assistant."),
        Message::user("Hello").with_author("Jane"),
        assistant(vec![Content::text("Hi there!"), call]).with_author("!@#$%John Smith^*)"),
        Message::tool(vec![Content::function_result("callid123", "theresult")]),
        Message::assistant("The answer is 42.").with_author("@#$#$@$"),
    ];
    let written = |options| {
        let request = ChatRequest::new(messages.to_vec(), options);
        let mut messages = completions::client().prepare(&request).unwrap().messages;
        for message in &mut messages {
            let calls = message.get_mut("tool_calls");
            for call in calls.and_then(Value::as_array_mut).into_iter().flatten() {
                let arguments = &mut call["function"]["arguments"];
                *arguments = serde_json::from_str(arguments.as_str().unwrap()).unwrap();
            }
        }
        messages
    };
    let function = json!({
        "name": "SomeFunction",
        "arguments": {"param1": "value1", "param2": 42},
    });
    let expected = [
        json!({"role": "system", "content": "You are a helpful assistant."}),
        json!({"role": "user", "name": "Jane", "content": "Hello"}),
        json!({
            "role": "assistant",
            "name": "JohnSmith",
            "content": "Hi there!",
            "tool_calls": [{"id": "callid123", "type": "function", "function": function}],
        }),
        json!({"role": "tool", "tool_call_id": "callid123", "content": "theresult"}),
        json!({"role": "assistant", "content": "The answer is 42."}),
    ];
    assert_eq!(written(ChatOptions::default()), expected);

    let parrot = "You talk like a parrot.";
    let options = ChatOptions {
        instructions: Some(parrot.into()),
        ..ChatOptions::default()
    };
    let with_instructions = written(options);
    assert_eq!(
        with_instructions[0],
        json!({"role": "system", "content": parrot})
    );
    assert_eq!(with_instructions[1..], expected);
}

#[test]
fn as_open_ai_response_tool_with_ai_function_tool_produces_valid_function_tool() {
    let schema = json!({"type": "object", "properties": {"name": {"type": "string"}}});
    let tool = Tool::declaration("test_function", "A test function for conversion", schema);
    assert_eq!(
        one_tool(tool),
        json!({
            "type": "function",
            "name": "test_function",
            "description": "A test function for conversion",
            "strict": false,
            "parameters": {
                "type": "object",
                "properties": {"name": {"type": "string"}},
                "additionalProperties": false,
            },
        })
    );
}

/// In .NET the caller can leave `strict` out. Here it is always written, and `false` is the default of the service.
#[test]
fn as_open_ai_response_text_format_handles_various_formats() {
    let format = |response_format| {
        let options = ChatOptions {
            response_format,
            ..ChatOptions::default()
        };
        body_of(options).get("text").cloned()
    };
    assert_eq!(format(None), None);
    assert_eq!(
        format(Some(ResponseFormat::Text)),
        Some(json!({"format": {"type": "text"}}))
    );
    assert_eq!(
        format(Some(ResponseFormat::JsonObject)),
        Some(json!({"format": {"type": "json_object"}}))
    );
    for strict in [false, true] {
        let schema = json!({"type": "integer"});
        let own = ResponseFormat::JsonSchema(JsonSchemaFormat {
            name: "my_schema".into(),
            schema: schema.clone().into(),
            strict,
            description: Some("A test schema".into()),
        });
        assert_eq!(
            format(Some(own)),
            Some(json!({"format": {
                "type": "json_schema",
                "name": "my_schema",
                "description": "A test schema",
                "schema": schema,
                "strict": strict,
            }}))
        );
    }
}

#[test]
fn as_open_ai_response_tool_with_hosted_web_search_tool_with_additional_properties_produces_valid_web_search_tool()
 {
    let tool = WebSearch {
        user_location: Some(UserLocation {
            country: Some("US".into()),
            region: Some("Region".into()),
            city: Some("City".into()),
            timezone: Some("UTC".into()),
        }),
        search_context_size: Some("high".into()),
        filters: None,
    };
    assert_eq!(
        one_tool(tool),
        json!({
            "type": "web_search",
            "user_location": {
                "type": "approximate",
                "country": "US",
                "region": "Region",
                "city": "City",
                "timezone": "UTC",
            },
            "search_context_size": "high",
        })
    );
}

#[test]
fn as_open_ai_response_tool_with_hosted_file_search_tool_with_vector_stores_produces_valid_file_search_tool()
 {
    let tool = FileSearch {
        vector_store_ids: vec!["vector-store-123".into()],
        ..FileSearch::default()
    };
    let expected = json!({"type": "file_search", "vector_store_ids": ["vector-store-123"]});
    assert_eq!(one_tool(tool), expected);
}

#[test]
fn as_open_ai_response_tool_with_hosted_file_search_tool_with_max_results_produces_valid_file_search_tool()
 {
    let tool = FileSearch {
        max_num_results: Some(10),
        ..FileSearch::default()
    };
    assert_eq!(one_tool(tool)["max_num_results"], 10);
}

#[test]
fn as_open_ai_response_tool_with_hosted_code_interpreter_tool_produces_valid_code_interpreter_tool()
{
    assert_eq!(
        one_tool(CodeInterpreter::default()),
        json!({"type": "code_interpreter", "container": {"type": "auto"}})
    );
}

#[test]
fn as_open_ai_response_tool_with_hosted_code_interpreter_tool_with_files_produces_valid_code_interpreter_tool()
 {
    let tool = CodeInterpreter {
        file_ids: vec!["file-123".into()],
        container: None,
    };
    assert_eq!(
        one_tool(tool)["container"],
        json!({"type": "auto", "file_ids": ["file-123"]})
    );
}

#[test]
fn as_open_ai_response_tool_with_hosted_image_generation_tool_without_media_type_preserves_unspecified_output_file_format()
 {
    assert_eq!(
        one_tool(ImageGeneration::default()),
        json!({"type": "image_generation"})
    );
}

#[test]
fn as_open_ai_response_tool_with_hosted_image_generation_tool_with_options_produces_valid_image_generation_tool()
 {
    let tool = ImageGeneration {
        model: Some("gpt-image-1".into()),
        output_format: Some("png".into()),
        size: Some("1024x1024".into()),
        partial_images: Some(2),
        ..ImageGeneration::default()
    };
    assert_eq!(
        one_tool(tool),
        json!({
            "type": "image_generation",
            "model": "gpt-image-1",
            "output_format": "png",
            "size": "1024x1024",
            "partial_images": 2,
        })
    );
}

#[test]
fn as_open_ai_response_tool_with_hosted_image_generation_tool_with_additional_properties_produces_valid_image_generation_tool()
 {
    let tool = ImageGeneration {
        model: Some("gpt-image-1".into()),
        output_format: Some("jpeg".into()),
        background: Some("transparent".into()),
        input_fidelity: Some("high".into()),
        moderation: Some("low".into()),
        output_compression: Some(50),
        quality: Some("high".into()),
        ..ImageGeneration::default()
    };
    assert_eq!(
        one_tool(tool),
        json!({
            "type": "image_generation",
            "model": "gpt-image-1",
            "output_format": "jpeg",
            "background": "transparent",
            "input_fidelity": "high",
            "moderation": "low",
            "output_compression": 50,
            "quality": "high",
        })
    );
}

fn server() -> HostedMcpServer {
    HostedMcpServer {
        name: "test-server".into(),
        url: "http://localhost:8000".into(),
        ..HostedMcpServer::default()
    }
}

#[test]
fn as_open_ai_response_tool_with_hosted_mcp_server_tool_with_description_produces_valid_mcp_tool() {
    let tool = HostedMcpServer {
        description: Some("A test MCP server".into()),
        ..server()
    };
    assert_eq!(one_tool(tool)["server_description"], "A test MCP server");
}

/// A mistake here lets tools run without a question.
#[test]
fn as_open_ai_response_tool_with_hosted_mcp_server_tool_with_always_require_approval_mode_produces_valid_mcp_tool()
 {
    let tool = HostedMcpServer {
        approval: Some(McpApproval::Always),
        ..server()
    };
    assert_eq!(one_tool(tool)["require_approval"], "always");
}

#[test]
fn as_open_ai_response_tool_with_hosted_file_search_tool_with_additional_properties_produces_valid_file_search_tool()
 {
    let filters = json!({"type": "eq", "key": "status", "value": "published"});
    let tool = FileSearch {
        vector_store_ids: vec!["vs_1".into()],
        max_num_results: Some(15),
        filters: Some(map(filters.clone())),
        ranking_options: Some(map(json!({"score_threshold": 0.5}))),
    };
    assert_eq!(
        one_tool(tool),
        json!({
            "type": "file_search",
            "vector_store_ids": ["vs_1"],
            "max_num_results": 15,
            "filters": filters,
            "ranking_options": {"score_threshold": 0.5},
        })
    );
}

#[test]
fn as_open_ai_response_tool_with_hosted_image_generation_tool_with_input_image_mask_produces_valid_image_generation_tool()
 {
    let mask = json!({"image_url": "data:image/png;base64,iVBORw=="});
    let tool = ImageGeneration {
        input_image_mask: Some(map(mask.clone())),
        ..ImageGeneration::default()
    };
    assert_eq!(one_tool(tool)["input_image_mask"], mask);
}

#[test]
fn as_open_ai_response_tool_with_hosted_tool_search_tool_produces_valid_tool_search_tool() {
    let expected = json!({"type": "tool_search", "execution": "server"});
    assert_eq!(one_tool(tool_search()), expected);
}
