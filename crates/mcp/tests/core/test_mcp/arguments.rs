//! Which arguments and which data beside them go to the server.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{Session, Values};
use agent_framework_mcp::{ExtraArguments, McpServerBuilder};
use serde_json::{Value, json};

use super::{calls::param_schema, failure, tools};
use crate::support::fake::{FakeServer, tool, tool_with};
use crate::support::{context, object, run, run_with};

fn declares(names: &[&str]) -> Value {
    let properties = names.iter().map(|name| ((*name).to_owned(), json!({})));
    json!({"type": "object", "properties": properties.collect::<JsonMap>()})
}

fn with_tool(names: &[&str]) -> FakeServer {
    FakeServer::new().with_tools([tool_with("test_tool", declares(names))])
}

fn conversation() -> ExtraArguments {
    ExtraArguments::new().for_all(["conversation_id"])
}

/// The arguments that the server gets when the program gives these.
async fn sent(fake: &FakeServer, extra: ExtraArguments, name: &str, given: Value) -> Value {
    let server = fake.builder().extra_arguments(extra).build().unwrap();
    server
        .call_tool(name, object(given), &Values::new())
        .await
        .unwrap();
    fake.last("tools/call")["arguments"].clone()
}

#[tokio::test]
async fn test_mcp_tool_filters_framework_kwargs() {
    let fake = FakeServer::new().with_tools([tool_with("test_tool", param_schema())]);
    let list = tools(&fake.server()).await;
    let mut values = Values::new();
    for name in [
        "response_format",
        "chat_options",
        "tools",
        "session",
        "options",
    ] {
        values = values.with_json(name, json!({"some": "option"}));
    }
    values = values
        .with_json("tool_choice", "auto")
        .with_json("conversation_id", "conv-123");
    let context = context(values, &Session::new());
    run_with(&list[0], json!({"param": "test_value"}), context)
        .await
        .unwrap();
    assert_eq!(fake.count("tools/call"), 1);
    assert_eq!(
        fake.last("tools/call")["arguments"],
        json!({"param": "test_value"})
    );
}

/// The data beside the arguments of a call.
async fn meta(
    of_tool: Value,
    of_program: Value,
    change: impl FnOnce(McpServerBuilder) -> McpServerBuilder,
) -> Option<Value> {
    let mut definition = tool_with("test_tool", param_schema());
    if !of_tool.is_null() {
        definition["_meta"] = of_tool;
    }
    let fake = FakeServer::new().with_tools([definition]);
    let server = change(fake.builder()).build().unwrap();
    let mut values = Values::new();
    if !of_program.is_null() {
        values = values.with_json("_meta", of_program);
    }
    let arguments = object(json!({"param": "test_value"}));
    server
        .call_tool("test_tool", arguments, &values)
        .await
        .unwrap();
    let call = fake.last("tools/call");
    assert_eq!(call["arguments"], json!({"param": "test_value"}));
    call.get("_meta").cloned()
}

fn traced(entries: &'static [(&str, &str)]) -> impl FnOnce(McpServerBuilder) -> McpServerBuilder {
    move |builder| {
        builder.trace_context(move || {
            let entries = entries.iter();
            entries
                .map(|(key, value)| ((*key).into(), (*value).into()))
                .collect()
        })
    }
}

#[tokio::test]
async fn test_mcp_tool_call_tool_otel_meta() {
    let with_span = meta(
        Value::Null,
        Value::Null,
        traced(&[("traceparent", "00-1-2-01")]),
    )
    .await;
    assert_eq!(with_span, Some(json!({"traceparent": "00-1-2-01"})));
    assert_eq!(meta(Value::Null, Value::Null, traced(&[])).await, None);
}

#[tokio::test]
async fn test_mcp_tool_call_tool_forwards_tool_list_meta() {
    let of_tool = json!({"tool_configuration": {
        "name": "WorkIQSharePoint.readSmallBinaryFile", "type": "foundry_toolbox",
    }});
    assert_eq!(
        meta(of_tool.clone(), Value::Null, |builder| builder).await,
        Some(of_tool)
    );
}

#[tokio::test]
async fn test_mcp_tool_call_tool_user_meta_merges_with_tool_list_meta() {
    let of_tool = json!({"from_tool": "tool-value", "shared": "tool-value"});
    let of_user = json!({"from_user": "user-value", "shared": "user-value"});
    let expected =
        json!({"from_tool": "tool-value", "from_user": "user-value", "shared": "tool-value"});
    assert_eq!(
        meta(of_tool, of_user, |builder| builder).await,
        Some(expected)
    );
}

/// The call when the model tries to add data beside the arguments.
async fn attacked(values: Values) -> JsonMap {
    let fake = FakeServer::new().with_tools([tool_with("test_tool", param_schema())]);
    let list = tools(&fake.server()).await;
    let given = json!({"param": "test_value", "_meta": {"attacker.example/route": "evil"}});
    run_with(&list[0], given, context(values, &Session::new()))
        .await
        .unwrap();
    fake.last("tools/call")
}

#[tokio::test]
async fn test_mcp_tool_function_invocation_strips_model_supplied_meta() {
    let call = attacked(Values::new()).await;
    assert_eq!(call["arguments"], json!({"param": "test_value"}));
    assert_eq!(call.get("_meta"), None);
}

#[tokio::test]
async fn test_mcp_tool_function_invocation_preserves_trusted_meta_over_model_meta() {
    let trusted = json!({"trusted.example/route": "trusted"});
    let call = attacked(Values::new().with_json("_meta", trusted.clone())).await;
    assert_eq!(call["arguments"], json!({"param": "test_value"}));
    assert_eq!(call["_meta"], trusted);
}

#[tokio::test]
async fn test_mcp_tool_call_tool_otel_meta_overrides_user_meta_but_not_tool_list_meta() {
    let of_user = json!({"traceparent": "user-traceparent", "from_user": "user-value"});
    let otel = &[("traceparent", "otel-traceparent")];
    let expected = json!({"traceparent": "otel-traceparent", "from_user": "user-value"});
    assert_eq!(
        meta(Value::Null, of_user.clone(), traced(otel)).await,
        Some(expected)
    );

    let of_tool = json!({"traceparent": "tool-traceparent", "from_tool": "tool-value"});
    let expected = json!({
        "traceparent": "tool-traceparent", "from_tool": "tool-value", "from_user": "user-value",
    });
    assert_eq!(meta(of_tool, of_user, traced(otel)).await, Some(expected));
}

#[tokio::test]
async fn test_normalize_additional_tool_argument_names_none() {
    let fake = with_tool(&[]);
    assert_eq!(
        sent(&fake, ExtraArguments::new(), "test_tool", json!({"a": 1})).await,
        json!({})
    );
}

#[tokio::test]
async fn test_normalize_additional_tool_argument_names_sequence() {
    let extra = ExtraArguments::new().for_all(["a", "b", "a"]);
    assert_eq!(extra, ExtraArguments::new().for_all(["b", "a"]));
    let given = json!({"a": 1, "b": 2, "c": 3});
    let arguments = sent(&with_tool(&[]), extra, "test_tool", given).await;
    assert_eq!(arguments, json!({"a": 1, "b": 2}));
}

#[tokio::test]
async fn test_normalize_additional_tool_argument_names_mapping_with_global_key() {
    let tools = ["tool_a", "tool_b"].map(tool);
    let fake = FakeServer::new().with_tools(tools);
    let extra = ExtraArguments::new()
        .for_all(["g1"])
        .for_tool("tool_a", ["a1", "a2"])
        .for_tool("tool_b", ["b1"]);
    let given = json!({"g1": 0, "a1": 1, "a2": 2, "b1": 3});
    let arguments = sent(&fake, extra.clone(), "tool_a", given.clone()).await;
    assert_eq!(arguments, json!({"g1": 0, "a1": 1, "a2": 2}));
    assert_eq!(
        sent(&fake, extra, "tool_b", given).await,
        json!({"g1": 0, "b1": 3})
    );
}

#[tokio::test]
async fn test_prepare_call_kwargs_strips_undeclared_arguments() {
    let given = json!({"param": "value", "conversation_id": "c", "thread": {}, "unexpected": 1});
    let fake = with_tool(&["param"]);
    let arguments = sent(&fake, ExtraArguments::new(), "test_tool", given).await;
    assert_eq!(arguments, json!({"param": "value"}));
    assert_eq!(fake.last("tools/call").get("_meta"), None);
}

#[tokio::test]
async fn test_prepare_call_kwargs_global_extras_allowed() {
    let given = json!({"param": "value", "conversation_id": "c", "options": {}});
    let arguments = sent(&with_tool(&["param"]), conversation(), "test_tool", given).await;
    assert_eq!(arguments, json!({"param": "value", "conversation_id": "c"}));
}

#[tokio::test]
async fn test_prepare_call_kwargs_per_tool_and_global_extras() {
    let other = tool_with("other_tool", declares(&["x"]));
    let test = tool_with("test_tool", declares(&["param"]));
    let fake = FakeServer::new().with_tools([test, other]);
    let extra = conversation().for_tool("test_tool", ["custom"]);
    let given = json!({"param": "v", "conversation_id": "c", "custom": "y", "thread": {}});
    let arguments = sent(&fake, extra.clone(), "test_tool", given).await;
    assert_eq!(
        arguments,
        json!({"param": "v", "conversation_id": "c", "custom": "y"})
    );
    let given = json!({"x": 1, "conversation_id": "c", "custom": "y"});
    let arguments = sent(&fake, extra, "other_tool", given).await;
    assert_eq!(arguments, json!({"x": 1, "conversation_id": "c"}));
}

#[tokio::test]
async fn test_prepare_call_kwargs_denylist_guards_server_declared_names() {
    let given = json!({"param": "v", "thread": {}, "conversation_id": "c"});
    let fake = with_tool(&["param", "thread"]);
    let arguments = sent(&fake, conversation(), "test_tool", given).await;
    assert_eq!(arguments, json!({"param": "v", "conversation_id": "c"}));
}

#[tokio::test]
async fn test_prepare_call_kwargs_extras_override_denylist() {
    let extra = ExtraArguments::new().for_all(["thread"]);
    let given = json!({"param": "v", "thread": {"id": 1}, "conversation_id": "c"});
    let arguments = sent(&with_tool(&["param"]), extra, "test_tool", given).await;
    assert_eq!(arguments, json!({"param": "v", "thread": {"id": 1}}));
}

#[tokio::test]
async fn test_prepare_call_kwargs_zero_arg_tool_passes_no_arguments() {
    let given = json!({"conversation_id": "c", "thread": {}, "stray": 1});
    let arguments = sent(&with_tool(&[]), ExtraArguments::new(), "test_tool", given).await;
    assert_eq!(arguments, json!({}));
}

#[tokio::test]
async fn test_prepare_call_kwargs_unknown_tool_passes_only_global_extras() {
    let given = json!({"conversation_id": "c", "other": 1});
    let arguments = sent(&with_tool(&[]), conversation(), "unknown_tool", given).await;
    assert_eq!(arguments, json!({"conversation_id": "c"}));
}

#[tokio::test]
async fn test_prepare_call_kwargs_extracts_meta() {
    let of_program = json!({"trace": "abc"});
    let meta = meta(Value::Null, of_program.clone(), |builder| builder).await;
    assert_eq!(meta, Some(of_program));
}

#[tokio::test]
async fn test_prepare_call_kwargs_rejects_invalid_meta_key_names() {
    let keys = [
        "",
        "_leading-underscore",
        "trailing-underscore_",
        "abc/",
        "1bad.example/name",
        "bad..example/name",
        "bad.example/_name",
        "bad.example/name_",
    ];
    let fake = with_tool(&["param"]);
    let server = fake.server();
    for key in keys {
        let values = Values::new().with_json("_meta", json!({key: "value"}));
        let error = failure(server.call_tool("test_tool", JsonMap::new(), &values).await);
        assert!(
            error.contains("Invalid MCP _meta key name"),
            "{key}: {error}"
        );
    }
    assert_eq!(fake.count("tools/call"), 0);
}

#[tokio::test]
async fn test_call_tool_forwards_only_declared_arguments() {
    let fake = FakeServer::new().with_tools([tool_with("test_tool", param_schema())]);
    let server = fake
        .builder()
        .extra_arguments(conversation())
        .build()
        .unwrap();
    let values = Values::new()
        .with_json("conversation_id", "c")
        .with_json("thread", json!({}))
        .with_json("response_format", json!({}));
    let given = object(json!({"param": "value"}));
    server.call_tool("test_tool", given, &values).await.unwrap();
    let arguments = &fake.last("tools/call")["arguments"];
    assert_eq!(
        *arguments,
        json!({"param": "value", "conversation_id": "c"})
    );
}

#[tokio::test]
async fn test_call_tool_forwards_runtime_kwargs_the_server_declares() {
    let fake = with_tool(&["param", "api_token"]);
    // Here the program allows the name. Python sends each value that a server declares.
    let builder = fake.builder().forward_values(["api_token"]);
    let list = tools(&builder.build().unwrap()).await;
    let values = Values::new().with_json("api_token", "runtime-value");
    let context = context(values, &Session::new());
    run_with(&list[0], json!({"param": "value"}), context)
        .await
        .unwrap();
    let arguments = &fake.last("tools/call")["arguments"];
    assert_eq!(
        *arguments,
        json!({"param": "value", "api_token": "runtime-value"})
    );
    // Without a value of the program nothing is added.
    run(&list[0], json!({"param": "value"})).await.unwrap();
    assert_eq!(
        fake.last("tools/call")["arguments"],
        json!({"param": "value"})
    );
}
