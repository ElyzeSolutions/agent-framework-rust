use agent_framework_compaction::ContextWindowCompactionStrategy;
use agent_framework_core::types::ErrorKind;

/// Parts of the room for input that are not possible.
const NO_PARTS: [f64; 4] = [0.0, -0.1, 1.1, f64::NAN];

fn window() -> ContextWindowCompactionStrategy {
    ContextWindowCompactionStrategy::new(1_000, 100).unwrap()
}

#[test]
fn constructor_zero_max_output_tokens_full_budget() {
    let strategy = ContextWindowCompactionStrategy::new(1_000_000, 0).unwrap();
    assert_eq!(strategy.input_budget_tokens(), 1_000_000);
}

#[test]
fn constructor_invalid_output_tokens_throws() {
    // The type of the number allows no negative one.
    for output in [1_000, 1_001] {
        let error = ContextWindowCompactionStrategy::new(1_000, output).err();
        assert_eq!(error.unwrap().kind(), ErrorKind::InvalidValue);
    }
}

#[test]
fn constructor_invalid_tool_eviction_threshold_throws() {
    for part in NO_PARTS {
        let error = window().with_thresholds(part, 1.0).err();
        assert_eq!(error.unwrap().kind(), ErrorKind::InvalidValue, "{part}");
    }
}

#[test]
fn constructor_invalid_truncation_threshold_throws() {
    for part in NO_PARTS {
        let error = window().with_thresholds(0.5, part).err();
        let error = error.unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(
            error
                .to_string()
                .contains("truncation_threshold must be in")
        );
    }
}

#[test]
fn constructor_equal_thresholds_succeeds() {
    let strategy = window().with_thresholds(0.7, 0.7).unwrap();
    assert_eq!(strategy.thresholds(), (0.7, 0.7));
}
