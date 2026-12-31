//! Texts with values, and formulas that cannot be read.

use std::time::Instant;

use agent_framework_declarative::{AllowedValues, Record, WorkflowFactory, WorkflowState};
use agent_framework_testkit::Logs;
use serde_json::json;

use crate::support::flow::{Flow, after, run};

fn state() -> WorkflowState {
    let mut state = WorkflowState::new(Record::new()).unwrap();
    state.set("Local.name", "ada").unwrap();
    state
}

#[test]
fn a_text_can_call_a_function() {
    let state = state();
    for (template, expected) in [
        ("Hi {Upper(Local.name)}!", "Hi ADA!"),
        ("{Concat(Local.name, \"}\")}", "ada}"),
        ("{Upper(Local.name)}{Local.name}", "ADAada"),
        ("{Upper(Local.name) }", "ADA"),
        ("{Upper(Local.name) & \"!\"}", "ADA!"),
    ] {
        assert_eq!(state.interpolate(template).unwrap(), expected);
    }
}

#[test]
fn a_call_in_a_text_names_a_value_of_the_environment() {
    let definition = json!({"text": "a {Upper(Env.PLACE)} {Env.PATH}"}).into();
    let names = AllowedValues::names_in(&definition);
    assert!(names.iter().eq(["PLACE"]), "{names:?}");
}

#[test]
fn braces_without_a_known_function_stay() {
    let state = state();
    for text in [
        "{unknown(Local.name)}",
        "{Upper(}",
        "{\"call\": \"Upper(1)\"}",
        "function f() { return g(1)}",
        "{f(ü",
    ] {
        assert_eq!(state.interpolate(text).unwrap(), text);
    }
}

#[test]
fn a_value_is_never_a_template() {
    let mut state = state();
    state.set("Local.evil", "{Upper(Local.name)}").unwrap();
    assert_eq!(
        state.interpolate("{Local.evil}").unwrap(),
        "{Upper(Local.name)}"
    );
}

#[test]
fn a_function_that_fails_is_an_error() {
    let error = state().interpolate("{Value(Local.name)}").unwrap_err();
    assert!(error.to_string().contains("line 1"), "{error}");
}

#[test]
fn a_long_text_of_open_calls_is_read_in_linear_time() {
    let text = "{Upper(".repeat(100_000);
    let start = Instant::now();
    assert_eq!(state().interpolate(&text).unwrap(), text);
    assert!(start.elapsed().as_secs() < 20);
}

#[tokio::test]
async fn an_unquoted_template_is_a_template() {
    let send = json!([{"kind": "SendActivity", "activity": {"Local.name": null}}]);
    let ran = run(after(json!({"Local.name": "Ada"}), send)).await;
    assert_eq!(ran.outputs(), ["Ada"]);
}

#[tokio::test]
async fn a_formula_that_cannot_be_read_fails_only_when_the_workflow_gets_there() {
    let logs = Logs::start();
    let broken =
        json!({"kind": "SetValue", "id": "bad", "path": "Local.x", "value": {"deep": ["=Upper("]}});
    let actions = json!([{"kind": "If", "condition": "=Local.go", "then": [broken]}]);
    let warnings = logs.warnings();
    assert_eq!(warnings.len(), 0);
    let flow = |go: bool| {
        let actions = after(json!({"Local.go": go}), actions.clone());
        Flow::with(
            WorkflowFactory::new(),
            json!({"name": "test", "actions": actions}),
        )
    };
    let warned = |lines: &[String]| {
        lines
            .iter()
            .any(|line| line.contains("'bad' (SetValue), field 'value'"))
    };
    let good = flow(false);
    assert!(warned(&logs.warnings()), "{:?}", logs.warnings());
    good.run(json!({})).await;
    let error = flow(true).try_run(json!({})).await.err().unwrap();
    assert!(error.to_string().contains("line 1, column"), "{error}");
}
