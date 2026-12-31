use agent_framework_tools::shell::parts::{
    OutputBuffer, TextBuffer, quote_posix, quote_powershell, truncate_head_tail,
};

fn truncate(text: &str, limit: usize) -> (String, bool) {
    truncate_head_tail(text.as_bytes(), limit).unwrap()
}

#[test]
fn test_streaming_capture_matches_truncation_with_bounded_storage() {
    let data: Vec<u8> = (0..128).collect::<Vec<u8>>().repeat(32);
    for limit in [1, 2, 5, 64] {
        for size in [1, 7, 1024] {
            let mut output = OutputBuffer::new(limit);
            for chunk in data.chunks(size) {
                output.append(chunk);
                assert!(output.kept() <= limit);
            }
            assert_eq!(output.format(), truncate_head_tail(&data, limit).unwrap());
        }
    }
}

#[test]
fn test_text_capture_preserves_decoding_and_strips_unbounded_trailing_newlines() {
    let ends = "\r\n".repeat(100);
    let data = [
        b"head\ncaf\xc3\xa9\xff",
        ends.as_bytes(),
        b"tail",
        ends.as_bytes(),
    ]
    .concat();
    for limit in [1, 5, 64] {
        let mut output = TextBuffer::new(limit).without_last_line_ends();
        for byte in &data {
            output.append(&[*byte]);
            assert!(output.kept() <= limit);
        }
        output.finish();
        let text = String::from_utf8_lossy(&data);
        let expected = truncate(text.trim_end_matches(['\r', '\n']), limit);
        assert_eq!(output.format(), expected);
    }
}

#[test]
fn test_truncate_under_cap_returns_original() {
    assert_eq!(truncate("hello", 100), ("hello".to_owned(), false));
}

#[test]
fn test_truncate_at_cap_returns_original() {
    assert_eq!(truncate("abcde", 5), ("abcde".to_owned(), false));
}

#[test]
fn test_truncate_over_cap_marks_truncated_and_reports_bytes() {
    let (text, truncated) = truncate("AAAAAAAAAA", 4);
    assert!(truncated);
    assert!(text.contains("truncated 6 bytes"));
    assert_eq!(text.matches('A').count(), 4);
}

#[test]
fn test_truncate_odd_cap_keeps_extra_byte_in_tail() {
    let (text, truncated) = truncate("ABCDEFGHIJ", 5);
    assert!(truncated);
    assert!(text.starts_with("AB\n["));
    assert!(text.ends_with("]\nHIJ"));
}

#[test]
fn test_truncate_text_uses_utf8_byte_budget() {
    let (text, truncated) = truncate(&"😀".repeat(10), 20);
    assert!(truncated);
    assert!(text.contains("truncated 20 bytes"));

    // The letters stay in their order, and one that the cut splits is not half there.
    let (text, truncated) = truncate("aaaaaaa🔥🔥🔥x\n", 20);
    assert!(truncated);
    let expected = "aaaaaaa\n[... truncated 1 bytes ...]\n🔥🔥x\n";
    assert_eq!(text, expected);
}

#[test]
fn test_truncate_zero_cap_raises() {
    let error = truncate_head_tail(b"abc", 0).unwrap_err();
    assert_eq!(error.to_string(), "cap must be positive; got 0");
}

#[test]
fn test_quote_posix_blocks_dollar_expansion() {
    assert_eq!(quote_posix("$(rm -rf /)"), "'$(rm -rf /)'");
}

#[test]
fn test_quote_posix_escapes_embedded_single_quote() {
    assert_eq!(quote_posix("it's fine"), r"'it'\''s fine'");
}

#[test]
fn test_quote_powershell_blocks_dollar_expansion() {
    assert_eq!(quote_powershell("$malicious"), "'$malicious'");
}

#[test]
fn test_quote_powershell_doubles_embedded_single_quote() {
    assert_eq!(quote_powershell("a'b"), "'a''b'");
}
