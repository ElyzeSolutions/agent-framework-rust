//! The limits of a formula that a program chooses, and what a formula can never do.

use agent_framework_declarative::{Formula, FormulaErrorKind, FormulaLimits};

#[test]
fn has_correct_maximum_expression_length() {
    let limits = FormulaLimits::default().length(2_000).depth(3);
    let sum = |terms| vec!["1"; terms].join("+");
    assert!(Formula::parse_within(&sum(999), limits).is_ok());
    let error = Formula::parse_within(&sum(1_001), limits).unwrap_err();
    assert_eq!(error.kind(), FormulaErrorKind::Limit);
}

/// No formula changes a variable.
#[test]
fn set_function_disabled_by_default() {
    let error = Formula::parse("Set(MyVariable, 1)").unwrap_err();
    assert_eq!(error.kind(), FormulaErrorKind::Function);
}
