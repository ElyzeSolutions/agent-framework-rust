use agent_framework_tools::shell::parts::OutputBuffer;

fn format(limit: usize, lines: &[&str]) -> (String, bool) {
    let mut output = OutputBuffer::new(limit);
    for line in lines {
        output.append(line.as_bytes());
        output.append(b"\n");
    }
    output.format()
}

#[test]
fn append_multi_byte_utf8_respects_byte_budget_and_never_splits_runes() {
    let (text, truncated) = format(32, &["🔥🔥🔥🔥🔥"; 200]);
    assert!(truncated);
    assert!(!text.contains('\u{FFFD}'), "{text}");
    assert!(text.starts_with("🔥🔥🔥🔥\n[") && text.ends_with("🔥\n"));
}

#[test]
fn append_multi_byte_utf8_exactly_at_cap_preserves_order_and_all_content() {
    let input = "aaaaaaa🔥🔥🔥";
    let expected = (format!("{input}\n"), false);
    assert_eq!(format(20, &[input]), expected);
}

#[test]
fn append_no_output_capacity_reports_dropped_bytes() {
    let expected = "\n[... truncated 6 bytes ...]\n".to_owned();
    assert_eq!(format(0, &["hello"]), (expected, true));
}
