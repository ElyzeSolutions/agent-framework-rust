use agent_framework_aws::{Frame, FrameReader};
use serde_json::json;

/// A message with a header of each type. botocore 1.45.11 reads it in the same way.
const ALL_TYPES: &str = "000000b80000008f3892020d0b3a6576656e742d7479706507000b6d65737361676553746f700379657300026e6f010462797465\
                         02070573686f727403000703696e740400000007046c6f6e67050000000000000007056279746573060002ff000474696d65080000\
                         000000000000047575696409010101010101010101010101010101010d3a6d6573736167652d747970650700056576656e747b2273\
                         746f70526561736f6e223a22656e645f7475726e227df8ef430b";

fn bytes(hex: &str) -> Vec<u8> {
    let digits = hex.as_bytes().chunks(2);
    digits
        .map(|two| u8::from_str_radix(std::str::from_utf8(two).unwrap(), 16).unwrap())
        .collect()
}

fn read(body: &[u8], size: usize) -> Vec<Frame> {
    let mut reader = FrameReader::default();
    let mut frames = Vec::new();
    for part in body.chunks(size) {
        reader.push(part);
        while let Some(frame) = reader.next_frame().unwrap() {
            frames.push(frame);
        }
    }
    assert!(!reader.is_cut());
    frames
}

#[test]
fn a_message_of_the_official_package_is_read() {
    let frames = read(&bytes(ALL_TYPES), usize::MAX);
    let [frame] = <[_; 1]>::try_from(frames).unwrap();
    assert_eq!(frame.event_type(), Some("messageStop"));
    assert_eq!(frame.headers.len(), 2);
    assert_eq!(frame.payload, r#"{"stopReason":"end_turn"}"#);
    assert_eq!(frame.failure(), None);
}

#[test]
fn messages_are_the_same_for_each_cut_of_the_body() {
    let frames = [
        Frame::event("messageStart", &json!({"role": "assistant"})),
        Frame::event("contentBlockDelta", &json!({"delta": {"text": "Zürich"}})),
        Frame::new([("a", "b")], ""),
    ];
    let mut body = Vec::new();
    for frame in &frames {
        body.extend(frame.to_bytes().unwrap());
    }
    for size in 1..=body.len() {
        assert_eq!(read(&body, size), frames, "{size}");
    }
}

#[test]
fn a_body_that_ends_inside_of_a_message_is_cut() {
    let body = bytes(ALL_TYPES);
    let mut reader = FrameReader::default();
    assert!(!reader.is_cut());
    reader.push(&body[..body.len() - 1]);
    assert_eq!(reader.next_frame(), Ok(None));
    assert!(reader.is_cut());
}

#[test]
fn a_changed_byte_is_an_error_and_never_a_panic() {
    let good = bytes(ALL_TYPES);
    for place in 0..good.len() {
        let mut bad = good.clone();
        bad[place] ^= 0x55;
        let mut reader = FrameReader::default();
        reader.push(&bad);
        assert!(reader.next_frame().is_err(), "{place}");
    }
}

/// The checksums are right, but the lengths and headers are nonsense.
#[test]
fn nonsense_with_right_checksums_is_an_error() {
    let long = Frame::new([("a", "b".repeat(70_000))], "");
    assert!(long.to_bytes().is_err());
    let long = Frame::new([("a", "b")], vec![0; 25 * 1024 * 1024]);
    assert!(long.to_bytes().is_err());

    // The text that is an answer of a proxy.
    let mut reader = FrameReader::default();
    reader.push(b"<html><body>Bad gateway</body></html>");
    let error = reader.next_frame().unwrap_err();
    assert!(error.to_string().contains("lengths"), "{error}");
}

#[test]
fn an_error_of_the_service_has_a_code_and_a_message() {
    let exception = Frame::new(
        [
            (":exception-type", "throttlingException"),
            (":message-type", "exception"),
        ],
        r#"{"message":"slow down"}"#,
    );
    let failure = exception.failure().unwrap();
    assert_eq!(failure.code, "throttlingException");
    assert_eq!(failure.message, "slow down");

    let error = Frame::new(
        [
            (":error-code", "InternalError"),
            (":error-message", "gone"),
            (":message-type", "error"),
        ],
        "",
    );
    let failure = error.failure().unwrap();
    assert_eq!(
        (failure.code.as_str(), failure.message.as_str()),
        ("InternalError", "gone")
    );
}

#[test]
fn a_message_does_not_show_its_data() {
    let frame = Frame::event("contentBlockDelta", &json!({"delta": {"text": "private"}}));
    let text = format!("{frame:?}");
    assert!(
        text.contains("contentBlockDelta") && !text.contains("private"),
        "{text}"
    );
}
