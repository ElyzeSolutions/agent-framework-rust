//! The values of formulas in the fields of an action, and the limits of a formula.

use agent_framework_declarative::{Formula, Record, WorkflowState};
use serde_json::{Value as Json, json};

use crate::support::flow::{Flow, run};

/// The value of a field after a formula.
async fn value(formula: &str) -> Json {
    let actions = json!([
        {"kind": "SetVariable", "variable": "Local.Text", "value": "Hello World"},
        {"kind": "SetVariable", "variable": "Local.Record", "value": {"SchemaName": "test"}},
        {"kind": "SetVariable", "variable": "Local.List", "value": ["a", "b"]},
        {"kind": "SetVariable", "variable": "Local.Value", "value": formula},
    ]);
    run(actions).await.get("Local.Value").clone()
}

fn sum(terms: usize) -> String {
    vec!["1"; terms].join("+")
}

/// The longest formula has 10,000 bytes. Its text is not in the error, because it can be long.
#[test]
fn value_expression_get_value_for_expression_over_maximum_length_throws() {
    let formula = sum(5_001);
    let error = Formula::parse(&formula).unwrap_err().to_string();
    assert!(
        error.contains("10000") || error.contains("10,000"),
        "{error}"
    );
    assert!(error.len() < 300, "{error}");
}

#[tokio::test]
async fn value_expression_get_value_for_expression_at_maximum_length_evaluates() {
    assert_eq!(value(&format!("={} ", sum(5_000))).await, 5_000);
}

/// .NET stops at 50 levels, this crate at 64.
#[test]
fn value_expression_get_value_for_nested_groups_over_parser_limit_throws() {
    let nested = |depth: usize| format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
    let state = WorkflowState::new(Record::new()).unwrap();
    assert_eq!(
        state.eval(&format!("={}", nested(50))).unwrap().to_json(),
        1
    );
    for depth in [65, 4_000] {
        assert!(Formula::parse(&nested(depth)).is_err());
    }
}

#[tokio::test]
async fn value_expression_get_value_for_wide_expression_evaluates() {
    let ones = vec!["1"; 1_000].join(",");
    assert_eq!(value(&format!("=Max({ones})")).await, 1);
}

/// The error names what went wrong and never shows the value.
#[tokio::test]
async fn expression_error_diagnostic_uses_reference_name() {
    for formula in [
        "=Value(Local.Setting)",
        "=Local.Setting + 1",
        "=Error(Local.Setting)",
    ] {
        let flow = Flow::of(json!([
            {"kind": "SetVariable", "variable": "Local.Setting", "value": "not-a-number"},
            {"kind": "SetVariable", "id": "use", "variable": "Local.Value", "value": formula},
        ]));
        let error = flow.try_run(json!({})).await.err().unwrap();
        let error = format!("{error} {error:?}");
        assert!(!error.contains("not-a-number"), "{error}");
        assert!(error.contains("line 1"), "{error}");
    }
}

#[tokio::test]
async fn bool_expression_get_value_for_formula() {
    assert_eq!(value("=true || false").await, true);
}

#[tokio::test]
async fn string_expression_get_value_for_formula() {
    assert_eq!(value("=\"A\" & \"B\"").await, "AB");
}

/// A record in a text is JSON in one line. .NET writes more lines.
#[tokio::test]
async fn string_expression_get_value_for_record() {
    let ran = run(json!([
        {"kind": "SetVariable", "variable": "Local.Record", "value": {"test": "value"}},
        {"kind": "SendActivity", "activity": "{Local.Record}"},
    ]));
    assert_eq!(ran.await.outputs(), ["{\"test\":\"value\"}"]);
}

#[tokio::test]
async fn int_expression_get_value_for_variable() {
    assert_eq!(value("=9223372036854775807").await, i64::MAX);
}

/// The numbers are decimals: a computer with binary numbers gives 33.300000000000004.
#[tokio::test]
async fn number_expression_get_value_for_formula() {
    assert_eq!(value("=31.1 + 2.2").await.to_string(), "33.3");
}

#[tokio::test]
async fn data_value_expression_get_value_for_variable() {
    assert_eq!(value("=Local.Text").await, "Hello World");
}

#[tokio::test]
async fn data_value_expression_get_value_for_data_value_expression_blank() {
    assert_eq!(value("=Local.Missing").await, Json::Null);
}

/// A field with fixed names takes a formula, too.
#[tokio::test]
async fn enum_expression_get_value_for_formula() {
    let ran = run(json!([
        {"kind": "SetVariable", "variable": "Local.Text", "value": "Hello"},
        {"kind": "ClearAllVariables", "variables": "=\"ConversationScoped\" & \"Variables\""},
    ]));
    assert_eq!(ran.await.get("Local"), &json!({}));
}

#[tokio::test]
async fn object_expression_get_value_for_variable() {
    assert_eq!(value("=Local.Record").await, json!({"SchemaName": "test"}));
}

#[tokio::test]
async fn array_expression_get_value_for_variable() {
    assert_eq!(value("=Local.List").await, json!(["a", "b"]));
}

#[tokio::test]
async fn array_expression_get_value_for_formula() {
    let ran = run(json!([
        {"kind": "Foreach", "source": "=[\"a\", \"b\"]", "actions": [
            {"kind": "SendActivity", "activity": "{Local.item}"},
        ]},
    ]));
    assert_eq!(ran.await.outputs(), ["a", "b"]);
}
