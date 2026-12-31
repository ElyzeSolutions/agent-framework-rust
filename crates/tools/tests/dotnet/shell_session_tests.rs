use agent_framework_tools::shell::parts::{quote_posix, truncate_head_tail};

#[test]
fn quote_posix_no_special_chars_wraps_in_single_quotes() {
    assert_eq!(quote_posix("/tmp/work"), "'/tmp/work'");
}

#[test]
fn truncate_head_tail_multi_byte_utf8_respects_byte_budget_and_rune_boundaries() {
    let input = "🔥".repeat(50);
    let (text, truncated) = truncate_head_tail(input.as_bytes(), 40).unwrap();
    assert!(truncated);
    let expected = "🔥🔥🔥🔥🔥";
    assert!(text.starts_with(expected) && text.ends_with(expected));
    assert_eq!(text.matches('🔥').count(), 10);
}

#[test]
fn truncate_head_tail_non_ascii_at_boundary_does_not_produce_replacement_char() {
    let input = "AAAA🔥BBBBCCCC🔥DDDD";
    for limit in 1..input.len() {
        let (text, truncated) = truncate_head_tail(input.as_bytes(), limit).unwrap();
        assert!(truncated);
        assert!(!text.contains('\u{FFFD}'), "{text}");
    }
}
