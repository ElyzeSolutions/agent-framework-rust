//! The limits that a program sets for formulas.

use agent_framework_declarative::{Formula, FormulaErrorKind, FormulaLimits};
/// `Abs(Abs(1))` with so many calls.
fn nested(calls: usize) -> String {
    format!("{}1{}", "Abs(".repeat(calls), ")".repeat(calls))
}

fn is_over(formula: &str, limits: FormulaLimits) -> bool {
    match Formula::parse_within(formula, limits) {
        Ok(_) => false,
        Err(error) => error.kind() == FormulaErrorKind::Limit,
    }
}

#[test]
fn options_without_limits_uses_defaults() {
    let limits = FormulaLimits::default();
    assert_eq!(limits, limits.length(10_000).depth(64));
    let spaces = |length: usize| format!("1{}", " ".repeat(length - 1));
    assert!(!is_over(&spaces(10_000), limits) && is_over(&spaces(10_001), limits));
    assert!(!is_over(&nested(63), limits) && is_over(&nested(64), limits));
}

/// A formula without a call has one level. No program can allow more levels than the reader has room for.
#[test]
fn options_with_both_limits() {
    let limits = FormulaLimits::default().length(5_000).depth(12);
    assert!(!is_over(&nested(11), limits) && is_over(&nested(12), limits));
    assert!(is_over(&vec!["1"; 2_501].join("+"), limits));
    assert!(is_over(&nested(1_000), limits.length(100_000).depth(1_000)));
}
