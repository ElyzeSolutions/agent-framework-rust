//! Options of a request, and which tools the model may use.

use agent_framework_core::types::{ErrorKind, JsonMap};
use agent_framework_core::{ChatOptions, Instructions, Tool, ToolChoice, ToolMode};
use serde_json::{Value, json};

fn choice(json: &Value) -> Option<ToolChoice> {
    ToolChoice::from_json(json).unwrap()
}

fn tool(name: &str) -> Tool {
    let schema = json!({"type": "object", "properties": {}});
    Tool::with_schema(name, "", schema, |_: JsonMap, _| async { "result" })
}

fn service(json: Value) -> Tool {
    let Value::Object(json) = json else {
        panic!("not an object")
    };
    Tool::service(json)
}

fn with_tools(tools: &[&Tool]) -> ChatOptions {
    ChatOptions {
        tools: tools.iter().map(|tool| (*tool).clone()).collect(),
        ..ChatOptions::default()
    }
}

fn with_choice(tool_choice: ToolChoice) -> ChatOptions {
    ChatOptions {
        tool_choice: Some(tool_choice),
        ..ChatOptions::default()
    }
}

/// The merge has exactly these tools, in this order.
#[track_caller]
fn assert_merged(base: &[&Tool], over: &[&Tool], expected: &[&Tool]) {
    let merged = with_tools(base).merge(&with_tools(over)).tools;
    assert_eq!(merged.len(), expected.len(), "{merged:?}");
    let all_same = merged
        .iter()
        .zip(expected)
        .all(|(one, other)| one.is_same(other));
    assert!(all_same, "{merged:?}");
}

#[test]
fn test_chat_tool_mode() {
    let required = ToolChoice::function("example_function");
    let allowed = ToolChoice::AUTO.only(["get_weather", "search_docs"]);
    for (choice, mode, function, tools) in [
        (ToolChoice::AUTO, ToolMode::Auto, None, None),
        (ToolChoice::REQUIRED, ToolMode::Required, None, None),
        (required, ToolMode::Required, Some("example_function"), None),
        (ToolChoice::NONE, ToolMode::None, None, None),
        (
            allowed,
            ToolMode::Auto,
            None,
            Some(["get_weather", "search_docs"].map(str::to_owned).to_vec()),
        ),
    ] {
        assert_eq!(choice.mode, mode);
        assert_eq!(choice.function.as_deref(), function);
        assert_eq!(choice.allowed, tools);
        choice.validate().unwrap();
    }
    assert_eq!(ToolChoice::AUTO.to_json(), json!({"mode": "auto"}));
    assert_eq!(ToolChoice::function("f"), ToolChoice::function("f"));
    assert_ne!(ToolChoice::function("f"), ToolChoice::REQUIRED);
}

#[test]
fn test_chat_tool_mode_from_dict() {
    let json = json!({"mode": "required", "required_function_name": "example_function"});
    let choice = choice(&json).unwrap();
    assert_eq!(choice.mode, ToolMode::Required);
    assert_eq!(choice.function.as_deref(), Some("example_function"));
    assert_eq!(choice.to_json(), json);
}

#[test]
fn test_chat_options_init() {
    let options = ChatOptions::default();
    assert_eq!(options.model, None);
    let options = ChatOptions {
        model: Some("gpt-4o".to_owned()),
        temperature: Some(0.7),
        ..ChatOptions::default()
    };
    assert_eq!(options.model.as_deref(), Some("gpt-4o"));
    assert_eq!(options.temperature, Some(0.7));
}

#[test]
fn test_chat_options_tool_choice_validation() {
    for name in ["auto", "required", "none"] {
        let expected = json!({"mode": name});
        assert_eq!(choice(&json!(name)).unwrap().to_json(), expected);
        assert_eq!(choice(&expected).unwrap().to_json(), expected);
    }
    // An empty list is valid: the caller allows no tool.
    for json in [
        json!({"mode": "required", "required_function_name": "example_function"}),
        json!({"mode": "auto", "allowed_tools": ["get_weather"]}),
        json!({"mode": "auto", "allowed_tools": ["get_weather", "search_docs"]}),
        json!({"mode": "required", "allowed_tools": ["get_weather"]}),
        json!({"mode": "auto", "allowed_tools": []}),
    ] {
        assert_eq!(choice(&json).unwrap().to_json(), json);
    }
    assert_eq!(choice(&json!(null)), None);

    for json in [
        json!("invalid_mode"),
        json!({"mode": "invalid_mode"}),
        json!({"mode": "auto", "required_function_name": "should_not_be_here"}),
        json!({"mode": "none", "allowed_tools": ["get_weather"]}),
        json!({"mode": "auto", "allowed_tools": "get_weather"}),
        json!({"mode": "auto", "allowed_tools": 123}),
        json!({"mode": "auto", "allowed_tools": ["get_weather", 123]}),
        json!({"allowed_tools": []}),
    ] {
        let error = ToolChoice::from_json(&json).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Content, "{json}");
    }
    // A choice that the program makes has the same rules.
    let wrong = ToolChoice {
        function: Some("f".to_owned()),
        ..ToolChoice::AUTO
    };
    assert!(wrong.validate().is_err());
    assert!(ToolChoice::NONE.only(["f"]).validate().is_err());
}

#[test]
fn test_chat_options_merge() {
    let (one, two) = (tool("simple_function"), tool("generic_tool"));
    let base = ChatOptions {
        model: Some("gpt-4o".to_owned()),
        logit_bias: [("x".to_owned(), 1.0)].into(),
        metadata: JsonMap::from_iter([("a".to_owned(), json!("b"))]),
        ..with_tools(&[&one])
    };
    let over = ChatOptions {
        model: Some("gpt-4.1".to_owned()),
        ..with_tools(&[&two])
    };
    let merged = base.merge(&over);
    assert_eq!(merged.model.as_deref(), Some("gpt-4.1"));
    assert_eq!(merged.logit_bias, base.logit_bias);
    assert_eq!(merged.metadata, base.metadata);
    assert_merged(&[&one], &[&two], &[&one, &two]);
}

fn parts(parts: &[Value]) -> Instructions {
    Instructions::Parts(parts.to_vec())
}

#[test]
fn test_append_instructions_combines_plain_strings() {
    let combined = Instructions::from("Base.").join("Added.".into());
    assert_eq!(combined, "Base.\nAdded.".into());
}

#[test]
fn test_append_instructions_returns_the_populated_side_when_one_is_empty() {
    let block = json!({"type": "text", "text": "Base."});
    let options = |instructions: Option<&str>| ChatOptions {
        instructions: instructions.map(Into::into),
        ..ChatOptions::default()
    };
    let merged = options(None).merge(&options(Some("Added.")));
    assert_eq!(merged.instructions, Some("Added.".into()));
    let merged = options(Some("Base.")).merge(&options(None));
    assert_eq!(merged.instructions, Some("Base.".into()));
    assert_eq!(parts(&[]).join("Added.".into()), "Added.".into());
    let blocks = parts(&[block]);
    assert_eq!(blocks.clone().join("".into()), blocks);
}

#[test]
fn test_append_instructions_preserves_structured_instructions() {
    let stable = json!({"type": "text", "text": "Stable.", "block_options": {"pinned": true}});
    let dynamic = json!({"type": "text", "text": "Dynamic."});
    let combined = parts(&[stable.clone(), dynamic.clone()]).join("Added.".into());
    // The first parts must stay unchanged for providers that treat them as a stable prefix.
    assert_eq!(combined, parts(&[stable, dynamic, json!("Added.")]));
}

#[test]
fn test_append_instructions_promotes_a_string_base_when_the_addition_is_structured() {
    let added = json!({"type": "text", "text": "Added."});
    let combined = Instructions::from("Base.").join(parts(std::slice::from_ref(&added)));
    assert_eq!(combined, parts(&[json!("Base."), added]));
}

#[test]
fn test_append_instructions_treats_a_single_mapping_as_one_element() {
    let block = json!({"type": "text", "text": "Stable.", "block_options": {"pinned": true}});
    let one = parts(std::slice::from_ref(&block));
    let combined = one.clone().join("Added.".into());
    assert_eq!(combined, parts(&[block.clone(), json!("Added.")]));
    let combined = Instructions::from("Base.").join(one);
    assert_eq!(combined, parts(&[json!("Base."), block]));
}

#[test]
fn test_chat_options_merge_preserves_structured_instructions() {
    let block = json!({"type": "text", "text": "Stable.", "block_options": {"pinned": true}});
    let base = ChatOptions {
        instructions: Some(parts(std::slice::from_ref(&block))),
        ..ChatOptions::default()
    };
    let over = ChatOptions {
        instructions: Some("Added.".into()),
        ..ChatOptions::default()
    };
    let merged = base.merge(&over).instructions.unwrap();
    assert_eq!(merged, parts(&[block, json!("Added.")]));
}

#[test]
fn test_chat_options_and_tool_choice_override() {
    let agent = ChatOptions {
        model: Some("gpt-4o".to_owned()),
        ..with_choice(ToolChoice::AUTO)
    };
    let merged = agent.merge(&with_choice(ToolChoice::REQUIRED));
    assert_eq!(merged.tool_choice, Some(ToolChoice::REQUIRED));
    assert_eq!(merged.model.as_deref(), Some("gpt-4o"));
}

#[test]
fn test_chat_options_and_tool_choice_none_in_other_uses_self() {
    let run = ChatOptions {
        model: Some("gpt-4.1".to_owned()),
        ..ChatOptions::default()
    };
    let merged = with_choice(ToolChoice::AUTO).merge(&run);
    assert_eq!(merged.tool_choice, Some(ToolChoice::AUTO));
    assert_eq!(merged.model.as_deref(), Some("gpt-4.1"));
}

#[test]
fn test_chat_options_and_tool_choice_with_tool_mode() {
    let merged = with_choice(ToolChoice::AUTO).merge(&with_choice(ToolChoice::REQUIRED));
    assert_eq!(merged.tool_choice.unwrap().mode, ToolMode::Required);
}

#[test]
fn test_chat_options_and_tool_choice_required_specific_function() {
    let run = with_choice(ToolChoice::function("get_weather"));
    let merged = with_choice(ToolChoice::AUTO).merge(&run);
    let choice = merged.tool_choice.unwrap();
    let expected = json!({"mode": "required", "required_function_name": "get_weather"});
    assert_eq!(choice.to_json(), expected);
}

#[test]
fn test_merge_chat_options_single_mapping_tool_is_not_spread_into_keys() {
    let own = tool("my_tool");
    let hosted = service(json!({"type": "web_search", "name": "ws"}));
    assert_merged(&[&own], &[&hosted], &[&own, &hosted]);
    assert_merged(&[&hosted], &[&own], &[&hosted, &own]);
}

/// A copy of a tool is the same tool.
#[test]
fn test_merge_chat_options_same_plain_callable_on_both_sides() {
    let own = tool("my_func");
    assert_merged(&[&own], &[&own.clone()], &[&own]);
}

#[test]
fn test_merge_chat_options_keeps_distinct_tool_with_same_name() {
    let (base, over) = (tool("lookup"), tool("lookup"));
    assert_merged(&[&base], &[&over], &[&base, &over]);
}

#[test]
fn test_merge_chat_options_keeps_tools_that_wrap_the_same_function() {
    fn lookup() -> std::future::Ready<&'static str> {
        std::future::ready("result")
    }
    let wrap = |name| Tool::with_schema(name, "", json!({}), |_: JsonMap, _| lookup());
    let (a, b, plain) = (wrap("a"), wrap("b"), wrap("lookup"));
    assert_merged(&[&a], &[&b], &[&a, &b]);
    assert_merged(&[&plain], &[&a], &[&plain, &a]);
    // A tool with changed facts has the same code and is another tool.
    let strict = a.clone().needs_approval();
    assert_merged(&[&a], &[&strict], &[&a, &strict]);
}

/// A tool of a provider can come from a Rust type. All its fields stay together.
#[test]
fn test_merge_chat_options_keeps_pydantic_provider_tool_whole() {
    #[derive(serde::Serialize)]
    struct ProviderTool {
        r#type: &'static str,
        container: &'static str,
    }
    let json = serde_json::to_value(ProviderTool {
        r#type: "code_interpreter",
        container: "auto",
    });
    let json = json.unwrap();
    let (own, provider) = (tool("my_tool"), service(json.clone()));
    assert_merged(&[&own], &[&provider], &[&own, &provider]);
    assert_merged(&[&provider], &[&own], &[&provider, &own]);
    let agent_framework_core::ToolRunner::Service(sent) = provider.runner() else {
        panic!("{provider:?}")
    };
    assert_eq!(Value::Object((**sent).clone()), json);
}
