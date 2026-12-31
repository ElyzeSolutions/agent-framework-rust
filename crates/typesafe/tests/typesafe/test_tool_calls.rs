//! Tools become questions, and answers become a call.

mod limits;
mod schemas;

use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_core::{Tool, ToolChoice};
use agent_framework_typesafe::plan::{PreviousCalls, ToolCallPlan};
use agent_framework_typesafe::{Question, Questions, SystemOneResponse};
use serde_json::{Value, json};

use crate::service::{body, choice};

fn function(name: &str, schema: Value) -> Tool {
    Tool::declaration(name, format!("{name} tool"), schema)
}

fn plan(tools: &[Tool], choice: &ToolChoice) -> Result<Option<ToolCallPlan>, Error> {
    ToolCallPlan::new(tools, choice, &Questions::new(), &PreviousCalls::new())
}

/// The model must call a tool, and none fits.
fn refused(tools: &[Tool], choice: &ToolChoice, texts: &[&str]) {
    let error = plan(tools, choice).err().expect("an error");
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    for text in texts {
        assert!(error.message().contains(text), "{error}");
    }
}

/// The tool does not fit: the model never sees it, and to ask for it is an error with these texts.
fn left_out(tool: Tool, texts: &[&str]) {
    let tools = [tool];
    assert!(plan(&tools, &ToolChoice::AUTO).unwrap().is_none());
    refused(&tools, &ToolChoice::REQUIRED, texts);
}

fn question(plan: &ToolCallPlan, name: &str) -> String {
    let question = plan.questions().get(name).expect(name);
    json!(question.as_json()).to_string()
}

fn read(answers: Value) -> SystemOneResponse {
    SystemOneResponse::read(body(answers).to_string().as_bytes()).unwrap()
}

#[test]
fn test_reserved_question_ids_are_rejected() {
    let own = Questions::new().with("__af_tool__.custom", Question::noul("?"));
    let tools = [function("noop", json!({}))];
    let plan = ToolCallPlan::new(&tools, &ToolChoice::AUTO, &own, &PreviousCalls::new());
    assert!(plan.err().unwrap().message().contains("reserved"));
}

#[test]
fn test_tool_choice_none_skips_compilation() {
    let tools = [function("unsupported", json!({"type": "string"}))];
    assert!(plan(&tools, &ToolChoice::NONE).unwrap().is_none());
}

#[test]
fn test_previous_calls_are_included_in_routing_and_argument_questions() {
    let city = json!({"enum": ["Seattle", "Amsterdam"], "type": "string"});
    let schema = json!({"type": "object", "properties": {"city": city}, "required": ["city"]});
    let call = JsonMap::from_iter([("city".to_owned(), "Seattle".into())]);
    let previous = PreviousCalls::from([("weather".to_owned(), vec![call])]);
    let tools = [function("weather", schema)];
    let plan = ToolCallPlan::new(&tools, &ToolChoice::AUTO, &Questions::new(), &previous);
    let plan = plan.unwrap().unwrap();
    assert!(question(&plan, "__af_tool__.route").contains("Seattle"));
    let argument = question(&plan, "__af_tool__.t0.a0.value");
    assert!(argument.contains("Seattle") && argument.contains("different value"));
}

#[test]
fn test_routing_criteria_include_function_names_with_identical_descriptions() {
    let names = ["start_worker", "stop_worker"];
    let tools = names.map(|name| Tool::declaration(name, "Manage worker lifecycle.", json!({})));
    let plan = plan(&tools, &ToolChoice::AUTO).unwrap().unwrap();
    let route = plan.questions().get("__af_tool__.route").unwrap().as_json();
    for (label, name) in ["t0", "t1"].into_iter().zip(names) {
        let text = route["criteria"][label].as_str().unwrap();
        assert!(text.contains(name) && text.contains("Manage worker lifecycle."));
    }
}

#[test]
fn test_required_tool_modes_validate_availability() {
    refused(&[], &ToolChoice::REQUIRED, &["no tools"]);
    let tools = [function("available", json!({}))];
    refused(&tools, &ToolChoice::function("missing"), &["unavailable"]);
}

#[test]
fn test_empty_allowed_tools_denies_all_tools() {
    let tools = [function("available", json!({}))];
    let nothing = ToolChoice::AUTO.only(Vec::<String>::new());
    assert!(plan(&tools, &nothing).unwrap().is_none());
    let nothing = ToolChoice::REQUIRED.only(Vec::<String>::new());
    refused(&tools, &nothing, &["no supported tools remain"]);
}

#[test]
fn test_unknown_route_and_missing_answers_are_rejected() {
    let tools = [function("noop", json!({}))];
    let plan = plan(&tools, &ToolChoice::AUTO).unwrap().unwrap();
    let unknown = json!({"__af_tool__.route": choice("unknown")});
    for (answers, text) in [
        (json!({}), "missing Choice"),
        (unknown, "unknown tool route"),
    ] {
        let error = plan.read(&read(answers)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
        assert!(error.message().contains(text));
    }
}
