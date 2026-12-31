//! The rules of an agent without settings.

use agent_framework_durable::{Retention, RetentionMode, StateBudget};

#[test]
fn test_old_constructor_uses_non_evicting_retention_defaults() {
    let rules = Retention::new();
    assert_eq!(rules.mode, RetentionMode::KeepAll);
    assert_eq!(rules.budget, StateBudget::Off);
    assert_eq!((rules.high, rules.low), (0.85, 0.70));
    assert_eq!(rules, Retention::default());
}
