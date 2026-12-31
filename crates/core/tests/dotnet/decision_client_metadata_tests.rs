use agent_framework_core::decision::{DecisionClientInfo, DecisionKind};

#[test]
fn supported_kinds_distinguishes_unknown_from_empty() {
    assert_eq!(DecisionClientInfo::new("one").supported_kinds, None);
    let empty = DecisionClientInfo::new("one").supported_kinds([]);
    assert_eq!(empty.supported_kinds, Some(Vec::new()));
}

#[test]
fn supported_kinds_deduplicates_preserving_first_occurrence_order() {
    use DecisionKind::{Binary, Choice};
    let info = DecisionClientInfo::new("one").supported_kinds([Choice, Binary, Choice, Binary]);
    assert_eq!(info.supported_kinds, Some(vec![Choice, Binary]));
}
