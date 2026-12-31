//! `FeatureUsageTests.cs`

use agent_framework_core::Settings;
use agent_framework_core::telemetry::{
    FEATURE_MASK_DISABLED, FeatureMask, with_token, without_token,
};

fn token(features: &[u8]) -> Option<String> {
    let mask = FeatureMask::new();
    assert!(features.iter().all(|&feature| mask.mark(feature)));
    mask.token()
}

#[test]
fn mark_used_boundary_index_produces_expected_token() {
    for (feature, expected) in [
        (0, "v1.1"),
        (63, "v1.8000000000000000"),
        (64, "v1.10000000000000000"),
        (127, "v1.80000000000000000000000000000000"),
    ] {
        assert_eq!(token(&[feature]).as_deref(), Some(expected));
    }
}

#[test]
fn get_token_bits_in_both_lanes_pads_low_lane() {
    assert_eq!(token(&[1, 65]).unwrap(), "v1.20000000000000002");
}

#[test]
fn get_token_empty_mask_returns_null() {
    assert_eq!(token(&[]), None);
}

#[test]
fn mark_used_disabled_does_not_accumulate() {
    for value in ["true", "TRUE", "TrUe", "1"] {
        let environment = agent_framework_core::Environment::empty();
        let off = environment.with(FEATURE_MASK_DISABLED, value);
        let off = Settings::new("").with_environment(off);
        let mask = FeatureMask::new();
        mask.mark_unless_disabled(0, &off);
        mask.mark_unless_disabled(127, &off);
        assert_eq!(mask.token(), None);
    }
}

#[test]
fn apply_to_user_agent_excluded_strips_only_valid_feature_comments() {
    for (agent, expected) in [
        ("app/1.0 (feat=v1.1)", "app/1.0"),
        ("(feat=v1.1)", ""),
        ("(feat=v1.1) app/1.0", "app/1.0"),
        ("app/1.0 (feat=v2.AB)", "app/1.0"),
        ("app/1.0 (feat=v1.1) (feat=v2.2)", "app/1.0"),
        // .NET keeps the second space. Python takes all of them, and Rust does the same.
        ("app/1.0  (feat=v1.1)", "app/1.0"),
    ] {
        assert_eq!(without_token(agent), expected, "{agent}");
    }
}

/// A text directly behind the bracket differs: Python takes the token out, .NET leaves it. Rust does the same as Python.
#[test]
fn apply_to_user_agent_no_token_preserves_header_without_valid_feature_comment_byte_for_byte() {
    for agent in [
        "",
        "app/1.0",
        "  app/1.0  ",
        "app/1.0 (custom=value)",
        "app/1.0 (feat=v1.)",
        "app/1.0 (feat=vx.1)",
        "app/1.0 (feat=v1.1g)",
        "app/1.0(feat=v1.1)",
    ] {
        assert_eq!(with_token(agent, None), agent);
    }
    let behind = without_token("app/1.0 (feat=v1.1)suffix");
    assert_eq!(behind, "app/1.0suffix");
}
