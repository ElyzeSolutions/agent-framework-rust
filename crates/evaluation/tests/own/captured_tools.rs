//! From the tools of a run to the tools of an item.

use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_core::{ExposedTools, Tool};
use agent_framework_evaluation::EvalItem;
use serde_json::json;

fn tool(name: &str, field: &str) -> Tool {
    let schema = json!({"type": "object", "properties": {field: {"type": "string"}}});
    Tool::declaration(name, "Test", schema)
}

/// An answer that calls `called`, of a run whose model calls had these tools.
fn answer(called: &str, calls: &[&[Tool]]) -> AgentResponse {
    let call = Content::function_call("c", called, "{}");
    let mut answer = AgentResponse::new(vec![Message::new(Role::ASSISTANT, vec![call])]);
    let mut exposed = ExposedTools::default();
    for tools in calls {
        exposed.record(tools);
    }
    exposed.write_to(&mut answer.additional_properties);
    answer
}

#[test]
fn an_item_has_the_tools_of_all_model_calls() {
    let answer = answer("a", &[&[tool("a", "x")], &[tool("b", "y")]]);
    let item = EvalItem::from_answer("Q", &answer);
    let item = item.with_tools_of(&answer, None).unwrap();
    let names: Vec<_> = item.tools.iter().map(Tool::name).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(
        item.tools[0].spec().parameters,
        tool("a", "x").spec().parameters
    );
    assert_eq!(item.tools[0].spec().description, "Test");
}

#[test]
fn a_called_tool_with_two_schemas_is_an_error_and_another_one_is_not() {
    let calls: [&[Tool]; 2] = [&[tool("a", "x")], &[tool("a", "y")]];
    let called = answer("a", &calls);
    let item = EvalItem::from_answer("Q", &called);
    let error = item.with_tools_of(&called, None).unwrap_err();
    assert!(error.to_string().contains("Tool 'a' changed input schema"));
    let not_called = answer("other", &calls);
    let item = EvalItem::from_answer("Q", &not_called);
    assert_eq!(
        item.with_tools_of(&not_called, None).unwrap().tools.len(),
        1
    );
}

#[test]
fn a_tool_of_the_service_is_not_in_an_item() {
    let search = json!({"type": "web_search"}).as_object().unwrap().clone();
    let tools = [Tool::service(search), tool("a", "x")];
    let item = EvalItem::new(Vec::new()).with_tools(tools);
    let names: Vec<_> = item.tools.iter().map(Tool::name).collect();
    assert_eq!(names, ["a"]);
}
