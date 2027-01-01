//! What the state of a workflow keeps, and how it counts.

use agent_framework_declarative::{
    AllowedValues, FormulaRandom, Record, StateLimits, Value, WorkflowState,
};
use serde_json::json;

fn small() -> WorkflowState {
    let limits = StateLimits::default().characters(1_000);
    WorkflowState::with_limits(Record::new(), limits).unwrap()
}

/// An allowed value has the same name with quotation marks.
#[test]
fn a_name_in_quotation_marks_finds_the_allowed_value() {
    for formula in ["=Env.REGION", "='Env'.REGION", "='Env'.'REGION'"] {
        let values = AllowedValues::none().with("REGION", "west");
        let state = WorkflowState::new(Record::new()).unwrap();
        let state = state.allowed_values(values);
        assert_eq!(state.eval(formula).unwrap(), "west".into(), "{formula}");
        let names = AllowedValues::names_in(&json!({"text": formula}).into());
        assert!(names.iter().eq(["REGION"]), "{formula}: {names:?}");
    }
}

#[test]
fn a_message_that_does_not_fit_is_in_neither_list() {
    let mut state = small();
    let lists = |state: &WorkflowState| {
        let count = |name| {
            state
                .conversation()
                .get(name)
                .unwrap()
                .as_table()
                .unwrap()
                .len()
        };
        (count("messages"), count("history"))
    };
    let message = |length: usize| Record::new().with("text", "x".repeat(length));
    assert!(state.add_message(message(550)).is_err());
    assert_eq!(lists(&state), (0, 0));
    // The place is free again.
    state.add_message(message(300)).unwrap();
    assert!(state.add_message(message(150)).is_err());
    assert_eq!(lists(&state), (1, 1));
    state.add_message(message(20)).unwrap();
    assert_eq!(lists(&state), (2, 2));
}

/// The state counts characters, so a text with values counts them too.
#[test]
fn the_limit_of_a_text_counts_characters() {
    let mut state = small();
    let city = "京".repeat(400);
    state.set("Local.city", city.as_str()).unwrap();
    assert_eq!(state.interpolate("{Local.city}").unwrap(), city);
    assert!(state.interpolate("{Local.city}{Local.city}").is_ok());
    assert!(state.interpolate(&"{Local.city}".repeat(3)).is_err());
    let long = format!("{{Local.city}}{}", "京".repeat(700));
    assert!(state.interpolate(&long).is_err());
}

/// A decimal is a decimal after a restart, and a floating point number is none.
#[test]
fn a_restart_does_not_change_a_comparison() {
    let mut state = WorkflowState::new(Record::new()).unwrap();
    for (name, value) in [("short", "=0.1"), ("whole", "=2"), ("long", "=1/3")] {
        let value = state.eval(value).unwrap();
        state.set(&format!("Local.{name}"), value).unwrap();
    }
    state.set("Local.float", Value::float(0.1)).unwrap();
    state
        .set("Local.list", vec![state.eval("=0.1").unwrap()])
        .unwrap();
    let json = serde_json::to_string(&state.to_json()).unwrap();
    let json = serde_json::from_str(&json).unwrap();
    let after = WorkflowState::from_json(&json, StateLimits::default()).unwrap();
    for formula in [
        "=Local.short + 0.2 = 0.3",
        "=First(Local.list).Value + 0.2 = 0.3",
        "=Local.float + 0.2 = 0.3",
        "=Local.whole + 0.1 = 2.1",
        "=Local.long * 3 = 1",
    ] {
        let [before, after] = [&state, &after].map(|state| state.eval(formula).unwrap());
        assert_eq!(before, after, "{formula}");
    }
    assert_eq!(after.eval("=Local.short + 0.2 = 0.3").unwrap(), true.into());
    assert_eq!(json["Local"]["float"], json!(0.1));
}

/// The value of an argument is the one that the function looked at, so one call takes one random number.
#[test]
fn a_function_evaluates_an_argument_one_time() {
    let next = |formula: &str| {
        let state = WorkflowState::new(Record::new()).unwrap();
        let state = state.formula_random(FormulaRandom::seeded(7));
        let value = state.eval(formula).unwrap();
        (value, state.eval("=Rand()").unwrap())
    };
    assert_eq!(next("=GUID(GUID())"), next("=GUID()"));
    assert_eq!(next("=Text(Rand())"), next("=\"\" & Rand()"));
    let year = "RandBetween(2001, 2009)";
    assert_eq!(
        next(&format!("=Year(Date({year}, 1, 1))")),
        next(&format!("={year}"))
    );
    let order = "If(Rand() < 0.5, SortOrder.Ascending, SortOrder.Descending)";
    let sorted = format!("=First(SortByColumns([{{a: 1}}, {{a: 2}}], a, {order})).a");
    assert_eq!(next(&sorted), next("=If(Rand() < 0.5, 1, 2)"));
}
