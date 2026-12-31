//! The place of a span as a text. It can come from a checkpoint of another program.

use agent_framework_core::telemetry::TraceContext;

const TRACE: u128 = 0x4bf9_2f35_77b3_4da6_a3ce_929d_0e0e_4736;
const SPAN: u64 = 0x00f0_67aa_0ba9_02b7;

fn read(text: &str) -> Option<(u128, u64, bool)> {
    let traceparent = text.to_owned();
    TraceContext { traceparent }.ids()
}

#[test]
fn a_place_is_the_header_of_the_w3c() {
    let place = TraceContext::new(TRACE, SPAN, true);
    let text = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    assert_eq!(place.traceparent, text);
    assert_eq!(place.ids(), Some((TRACE, SPAN, true)));
    let dropped = TraceContext::new(1, 2, false);
    assert_eq!(dropped.ids(), Some((1, 2, false)));
    // A later version can say more.
    assert!(read(&text.replacen("00", "01", 1)).is_some());
    assert!(read(&format!("{}-more", text.replacen("00", "01", 1))).is_some());
}

#[test]
fn another_text_is_no_place() {
    let long = "a".repeat(1_000_000);
    for text in [
        "",
        "-",
        "---",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01-more",
        "ff-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        "00-4BF92F3577B34DA6A3CE929D0E0E4736-00f067aa0ba902b7-01",
        "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
        "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
        "00-+bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        "00-4bf92f3577b34da6a3ce929d0e0e473é-00f067aa0ba902b7-01",
        &long,
    ] {
        assert_eq!(
            read(text),
            None,
            "{}",
            text.chars().take(60).collect::<String>()
        );
    }
}
