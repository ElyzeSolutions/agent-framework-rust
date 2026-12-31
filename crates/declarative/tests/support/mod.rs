//! What the tests of this crate share.

pub mod agents;
pub mod flow;
pub mod http;
pub mod link;
pub mod mcp;
pub mod site;
pub mod tools;

use agent_framework_declarative::{Formula, FormulaError, Record, Value, WorkflowState};

/// Reads a part of a definition from JSON, without any allowed value.
macro_rules! read {
    ($type:ident, $($json:tt)+) => {
        agent_framework_declarative::$type::from_value(
            &serde_json::json!($($json)+).into(),
            &agent_framework_declarative::AllowedValues::none(),
        )
        .unwrap()
    };
}
pub(crate) use read;

/// A text of a definition.
#[expect(
    clippy::unnecessary_wraps,
    reason = "each text of a definition is optional"
)]
pub fn text(text: &str) -> Option<String> {
    Some(text.to_owned())
}

/// A state with these variables: `{"Local.name": "Alice"}`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "a test writes `json!` in place"
)]
pub fn state(variables: serde_json::Value) -> WorkflowState {
    let mut state = WorkflowState::new(Record::new()).unwrap();
    for (path, value) in variables.as_object().unwrap() {
        state.set(path, value).unwrap();
    }
    state
}

/// The value of a formula as JSON. Each name is a variable of the formula.
#[track_caller]
pub fn value(formula: &str, names: serde_json::Value) -> serde_json::Value {
    let result = try_value(formula, names);
    result.unwrap_or_else(|error| panic!("{formula}: {error}"))
}

/// The same with the error.
#[expect(
    clippy::needless_pass_by_value,
    reason = "a test writes `json!` in place"
)]
pub fn try_value(
    formula: &str,
    names: serde_json::Value,
) -> Result<serde_json::Value, FormulaError> {
    let names: Record = names.as_object().unwrap().into();
    let value = Formula::parse(formula)?.evaluate_or_blank(&names)?;
    Ok(value.to_json())
}

/// A formula of a state gives this value.
#[track_caller]
pub fn gives(state: &WorkflowState, formula: &str, expected: impl Into<Value>) {
    let value = state.eval(formula);
    let value = value.unwrap_or_else(|error| panic!("{formula}: {error}"));
    assert_eq!(value, expected.into(), "{formula}");
}
