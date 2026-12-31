use agent_framework_tools::shell::OutputLimits;
use agent_framework_tools::shell::parts::{CommandOutput, parse_status};

fn output(marker: &str, stdout: usize, stderr: usize) -> CommandOutput {
    CommandOutput::new(marker, OutputLimits { stdout, stderr })
}

#[test]
fn test_completion_marker_survives_read_boundaries_with_tiny_allowance() {
    let marker = "__AF_END_test_tag__";
    let data = format!("prefix\r\n{marker}_42\r\nignored");
    for split in 1..=20 {
        let mut output = output(marker, 1, 8);
        for part in data.as_bytes().chunks(split) {
            output.read_stdout(part).unwrap();
            assert!(output.pending_bytes() <= marker.len() + 32);
        }
        assert_eq!(output.exit_code(), Some(42), "{split}");
        let expected = ("\n[... truncated 5 bytes ...]\nx".to_owned(), true);
        assert_eq!(output.stdout().format(), expected, "{split}");
    }
}

#[test]
fn test_completion_parser_bounds_output_before_and_after_marker() {
    let marker = "__AF_END_test__";
    let mut output = output(marker, 16, 8);
    for _ in 0..1000 {
        output
            .read_stdout("not-a-marker".repeat(100).as_bytes())
            .unwrap();
        assert!(output.pending_bytes() < marker.len());
        assert!(output.stdout().kept() <= 16);
    }
    let end = format!("{marker}_-7\n{}", "discard".repeat(1000));
    output.read_stdout(end.as_bytes()).unwrap();
    assert_eq!(output.exit_code(), Some(-7));
    assert_eq!(output.pending_bytes(), 0);
}

#[test]
fn test_completion_parser_rejects_unbounded_exit_status() {
    let mut output = output("marker", 1, 8);
    let error = output.read_stdout(format!("marker_{}", "1".repeat(1000)).as_bytes());
    let error = error.unwrap_err().to_string();
    assert!(error.contains("oversized exit status"), "{error}");
}

#[test]
fn test_completion_parser_finishes_partial_exit_status() {
    let mut output = output("marker", 8, 1);
    output.read_stdout(b"hello\nmarker_12").unwrap();
    assert_eq!(output.exit_code(), None);
    output.finish();
    assert_eq!(output.exit_code(), Some(12));
    assert_eq!(output.stdout().format(), ("hello".to_owned(), false));
}

#[test]
fn test_partial_completion_marker_does_not_count_toward_output_overflow() {
    let marker = "__AF_END_test_tag__";
    let mut output = output(marker, 1, 8);
    for byte in marker.bytes() {
        output.read_stdout(&[byte]).unwrap();
        assert_eq!(output.stdout_bytes(), 0);
    }
    output.read_stdout(b"_0\n").unwrap();
    assert_eq!(output.exit_code(), Some(0));
}

#[test]
fn test_parse_rc_zero() {
    assert_eq!(parse_status(b"_0\n"), 0);
}

#[test]
fn test_parse_rc_positive() {
    assert_eq!(parse_status(b"_127\n"), 127);
}

#[test]
fn test_parse_rc_negative() {
    assert_eq!(parse_status(b"_-1\n"), -1);
    assert_eq!(parse_status(b"_-15\n"), -15);
}

#[test]
fn test_parse_rc_crlf() {
    assert_eq!(parse_status(b"_42\r\n"), 42);
}

#[test]
fn test_parse_rc_no_trailing_newline() {
    assert_eq!(parse_status(b"_5"), 5);
}

#[test]
fn test_parse_rc_missing_underscore_returns_minus_one() {
    assert_eq!(parse_status(b"42\n"), -1);
}

#[test]
fn test_parse_rc_empty_returns_minus_one() {
    assert_eq!(parse_status(b""), -1);
}

#[test]
fn test_parse_rc_only_underscore_returns_minus_one() {
    assert_eq!(parse_status(b"_\n"), -1);
}

#[test]
fn test_parse_rc_non_digit_returns_minus_one() {
    assert_eq!(parse_status(b"_abc\n"), -1);
}

#[test]
fn test_parse_rc_stops_at_first_non_digit() {
    assert_eq!(parse_status(b"_7 extra junk\n"), 7);
}

#[test]
fn test_parse_rc_partial_digits_then_garbage() {
    assert_eq!(parse_status(b"_12x34\n"), 12);
    // A number that no system gives.
    assert_eq!(parse_status(b"_99999999999999\n"), -1);
}
