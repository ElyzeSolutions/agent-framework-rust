//! The probabilities of the tokens.

use serde_json::json;

use crate::answers::{delta, update};

#[test]
fn test_get_metadata_from_response() {
    let mut event = delta("output_text", "msg_1", "test");
    event["logprobs"] = json!({"token": "test", "probability": 0.9});
    let props = update(event.clone()).additional_properties.unwrap();
    assert_eq!(props["logprobs"]["token"], "test");

    event["logprobs"] = json!(null);
    assert_eq!(update(event).additional_properties, None);
}
