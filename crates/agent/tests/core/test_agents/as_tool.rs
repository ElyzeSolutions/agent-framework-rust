//! An agent as a tool: its shape, its name, its argument and its updates.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{AgentTool, ChatAgent};
use agent_framework_core::types::{ConsentRequest, Content, ErrorKind};
use agent_framework_core::{Agent, ToolContext, ToolError};
use agent_framework_testkit::{FakeClient, answer, in_time, update};
use serde_json::json;

use crate::support::{map, only_text};

fn agent(name: &str, description: &str) -> ChatAgent {
    let builder = ChatAgent::builder(FakeClient::default()).name(name);
    builder.description(description).build().unwrap()
}

#[test]
fn test_chat_agent_as_tool_basic() {
    let tool = agent("TestAgent", "Test agent for as_tool");
    let tool = tool.to_tool().build().unwrap();
    assert_eq!(tool.name(), "TestAgent");
    assert_eq!(tool.spec().description, "Test agent for as_tool");
    assert!(!tool.spec().needs_approval);
}

#[test]
fn test_chat_agent_as_tool_records_the_agent_it_delegates_to() {
    let agent: Arc<dyn Agent> = Arc::new(agent("TestAgent", "Test agent for as_tool"));
    let tool = AgentTool::new(Arc::clone(&agent)).build().unwrap();
    assert!(Arc::ptr_eq(tool.agent().unwrap(), &agent));
    let saved = serde_json::to_string(&tool.to_json()).unwrap();
    assert!(!saved.contains(&*agent.info().id));
}

#[test]
fn test_chat_agent_as_tool_copies_keep_pointing_at_the_wrapped_agent() {
    let agent: Arc<dyn Agent> = Arc::new(agent("TestAgent", "Test agent for as_tool"));
    let tool = AgentTool::new(Arc::clone(&agent)).build().unwrap();
    let copies = [
        tool.clone(),
        tool.clone().needs_approval(),
        tool.with_result_parser(|value| value.to_string()),
    ];
    for copy in copies {
        assert!(Arc::ptr_eq(copy.agent().unwrap(), &agent));
    }
}

#[test]
fn test_chat_agent_as_tool_custom_parameters() {
    let tool = agent("TestAgent", "Original description").to_tool();
    let tool = tool
        .name("CustomTool")
        .description("Custom description")
        .argument("query")
        .argument_description("Custom input description")
        .needs_approval()
        .build()
        .unwrap();
    assert_eq!(tool.name(), "CustomTool");
    assert_eq!(tool.spec().description, "Custom description");
    assert!(tool.spec().needs_approval);
    let schema = &tool.spec().parameters;
    assert_eq!(
        schema["properties"]["query"]["description"],
        "Custom input description"
    );
}

#[test]
fn test_chat_agent_as_tool_defaults() {
    let agent = ChatAgent::builder(FakeClient::default()).name("TestAgent");
    let tool = agent.build().unwrap().to_tool().build().unwrap();
    assert_eq!(tool.name(), "TestAgent");
    assert_eq!(tool.spec().description, "");
    let expected = json!({
        "type": "object",
        "properties": {"task": {"type": "string", "description": "Task for TestAgent"}},
        "required": ["task"],
        "additionalProperties": false,
    });
    assert_eq!(*tool.spec().parameters, expected);
}

#[test]
fn test_chat_agent_as_tool_no_name() {
    let agent = ChatAgent::builder(FakeClient::default()).build().unwrap();
    let error = agent.to_tool().build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("Agent tool name cannot be None"));
    assert!(agent.to_tool().name("named").build().is_ok());
}

#[tokio::test]
async fn test_chat_agent_as_tool_function_execution() {
    let tool = agent("TestAgent", "Test agent").to_tool().build().unwrap();
    let call = tool.invoke(map(json!({"task": "Hello"})), ToolContext::default());
    let result = in_time(call).await.unwrap();
    assert_eq!(only_text(&result), "test response - Hello");
}

#[tokio::test]
async fn test_chat_agent_as_tool_with_stream_callback() {
    let texts = ["test streaming response ", "another update"];
    let updates = texts.map(|text| update(vec![Content::text(text)]));
    let client = FakeClient::new([updates.to_vec()]);
    let agent = ChatAgent::builder(client).name("StreamingAgent");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let list = Arc::clone(&seen);
    let tool = agent.build().unwrap().to_tool();
    let tool = tool.on_update(move |update, _| {
        list.lock().unwrap().push(update.text());
        std::future::ready(())
    });
    let call = map(json!({"task": "Hello"}));
    let tool = tool.build().unwrap();
    let result = in_time(tool.invoke(call, ToolContext::default()));
    assert_eq!(only_text(&result.await.unwrap()), texts.concat());
    assert_eq!(*seen.lock().unwrap(), texts);
}

#[tokio::test]
async fn test_chat_agent_as_tool_with_custom_arg_name() {
    let tool = agent("CustomArgAgent", "").to_tool().argument("prompt");
    let tool = tool.argument_description("Custom prompt input");
    let call = map(json!({"prompt": "Test prompt"}));
    let tool = tool.build().unwrap();
    let result = in_time(tool.invoke(call, ToolContext::default()));
    let result = result.await.unwrap();
    assert_eq!(only_text(&result), "test response - Test prompt");
}

#[tokio::test]
async fn test_chat_agent_as_tool_with_async_stream_callback() {
    let seen = Arc::new(Mutex::new(String::new()));
    let text = Arc::clone(&seen);
    let tool = agent("AsyncStreamingAgent", "").to_tool();
    let tool = tool.on_update(move |update, _| {
        let text = Arc::clone(&text);
        async move {
            tokio::task::yield_now().await;
            text.lock().unwrap().push_str(&update.text());
        }
    });
    let call = map(json!({"task": "Hello"}));
    let tool = tool.build().unwrap();
    let result = in_time(tool.invoke(call, ToolContext::default()));
    assert_eq!(only_text(&result.await.unwrap()), *seen.lock().unwrap());
}

#[test]
fn test_chat_agent_as_tool_name_sanitization() {
    let names = [
        ("Invoice & Billing Agent", "Invoice_Billing_Agent"),
        ("Travel & Logistics Agent", "Travel_Logistics_Agent"),
        ("Agent@Company.com", "Agent_Company_com"),
        (
            "Agent___Multiple___Underscores",
            "Agent_Multiple_Underscores",
        ),
        ("123Agent", "_123Agent"),
        ("9to5Helper", "_9to5Helper"),
        ("@@@", "agent"),
    ];
    for (name, expected) in names {
        let tool = agent(name, "Test agent").to_tool().build().unwrap();
        assert_eq!(tool.name(), expected);
    }
}

#[tokio::test]
async fn test_as_tool_raises_on_user_input_request() {
    let consent_link = "https://login.example.com/consent".to_owned();
    let consent = Content::from(ConsentRequest {
        id: None,
        consent_link,
    });
    let client = FakeClient::new([answer(vec![consent.clone()])]);
    let agent = ChatAgent::builder(client).name("OAuthAgent").build();
    let tool = agent.unwrap().to_tool().build().unwrap();
    let call = map(json!({"task": "Do something"}));
    let error = in_time(tool.invoke(call, ToolContext::default())).await;
    let Err(ToolError::NeedsInput(contents)) = error else {
        panic!("the consent must go to the caller: {error:?}");
    };
    assert_eq!(contents, [consent]);
}
