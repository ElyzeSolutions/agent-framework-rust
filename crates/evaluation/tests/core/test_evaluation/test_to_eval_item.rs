//! An item of an answer, and its tools.

use agent_framework_core::types::{AgentResponse, ErrorKind, JsonMap, Message, Role};
use agent_framework_core::{Agent, AgentInfo, AgentStream, ResponseStream, RunRequest, Tool};
use agent_framework_evaluation::EvalItem;
use serde_json::{Value, json};

/// Has tools and never runs.
struct WithTools(AgentInfo, Vec<Tool>);

impl Agent for WithTools {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn tools(&self) -> Vec<Tool> {
        self.1.clone()
    }

    fn respond(&self, _request: RunRequest) -> AgentStream {
        ResponseStream::generate(async |_| Ok(AgentResponse::default()))
    }
}

fn agent(tools: &[&Tool]) -> WithTools {
    let tools = tools.iter().map(|tool| (*tool).clone()).collect();
    WithTools(AgentInfo::default(), tools)
}

fn tool(name: &str) -> Tool {
    Tool::declaration(name, "", json!({"type": "object", "properties": {}}))
}

fn answer(text: &str) -> AgentResponse {
    AgentResponse::new(vec![Message::assistant(text)])
}

fn has_exactly(item: &EvalItem, tools: &[&Tool]) -> bool {
    item.tools.len() == tools.len() && item.tools.iter().zip(tools).all(|(a, b)| a.is_same(b))
}

#[test]
fn test_string_query() {
    let item = EvalItem::from_answer("What's the weather?", &answer("The weather is sunny."));
    assert_eq!(item.query(), "What's the weather?");
    assert_eq!(item.response(), "The weather is sunny.");
    let roles: Vec<_> = item.conversation().iter().map(|it| &it.role).collect();
    assert_eq!(roles, [&Role::USER, &Role::ASSISTANT]);
}

#[test]
fn test_message_query() {
    let query = [Message::system("Be helpful."), Message::user("Hello")];
    let item = EvalItem::from_answer(query, &answer("Hi there!"));
    assert_eq!(item.query(), "Hello");
    assert_eq!(item.conversation().len(), 3);
}

#[test]
fn test_with_context() {
    let item = EvalItem::from_answer("Question?", &answer("Answer."))
        .with_context("Some reference document.");
    assert_eq!(item.context.as_deref(), Some("Some reference document."));
}

#[test]
fn test_with_explicit_tools() {
    let item =
        EvalItem::from_answer("Find info", &answer("Found it.")).with_tools([tool("search")]);
    assert_eq!(item.tools.len(), 1);
    assert_eq!(item.tools[0].name(), "search");
}

#[test]
fn test_with_agent_and_mcp_tools() {
    let (own, of_server) = (tool("calculate"), tool("search"));
    let agent = agent(&[&own, &own, &of_server]);
    let answer = answer("Done");
    let item = EvalItem::from_answer("Research this", &answer)
        .with_tools_of(&answer, Some(&agent))
        .unwrap();
    assert!(has_exactly(&item, &[&own, &of_server]));
}

#[test]
fn test_explicit_tools_override_agent() {
    let (own, explicit) = (tool("agent_tool"), tool("explicit_tool"));
    let answer = answer("Done");
    let item = EvalItem::from_answer("Test", &answer)
        .with_tools_of(&answer, Some(&agent(&[&own])))
        .unwrap()
        .with_tools([explicit.clone()]);
    assert!(has_exactly(&item, &[&explicit]));
}

#[test]
fn test_explicit_empty_tools_override_agent() {
    let answer = AgentResponse::default();
    let item = EvalItem::from_answer("Test", &answer)
        .with_tools_of(&answer, Some(&agent(&[&tool("unused")])))
        .unwrap()
        .with_tools([]);
    assert!(item.tools.is_empty());
}

#[test]
fn test_invalid_serialized_tool_metadata_raises() {
    for metadata in [
        Value::Null,
        json!([]),
        json!({"weather": null}),
        json!({"": {"description": "", "input_schema": {}}}),
        json!({"weather": {"description": null, "input_schema": {}}}),
        json!({"weather": {"description": "", "input_schema": []}}),
        json!({"weather": {"description": "", "input_schema": {}, "schema_changed": "yes"}}),
    ] {
        let mut answer = AgentResponse::default();
        let properties = [("agent_framework.evaluation".to_owned(), metadata.clone())];
        answer.additional_properties = JsonMap::from_iter(properties);
        let item = EvalItem::from_answer("Weather?", &answer);
        let error = item.clone().with_tools_of(&answer, None).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        let text = error.to_string();
        assert!(
            text.contains("agent_framework.evaluation"),
            "{metadata}: {text}"
        );
        let explicit = tool("explicit");
        assert!(has_exactly(
            &item.with_tools([explicit.clone()]),
            &[&explicit]
        ));
    }
}
