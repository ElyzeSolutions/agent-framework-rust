use std::collections::HashSet;

use agent_framework_core::decision::UnansweredReason;

#[test]
fn unanswered_reason_uses_case_insensitive_equality() {
    let custom = UnansweredReason::new("Provider_Filter").unwrap();
    let small = UnansweredReason::new("provider_filter").unwrap();
    assert_eq!(small, custom);
    assert!(HashSet::from([small]).contains(&custom));
    let refusal = UnansweredReason::refusal();
    assert_ne!(custom, refusal);
    assert_eq!(refusal.to_string(), "refusal");
    assert!(UnansweredReason::new("Refusal").unwrap().is_refusal());
    UnansweredReason::new(" ").unwrap_err();
}
