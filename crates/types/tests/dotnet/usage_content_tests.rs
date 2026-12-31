//! `Contents/UsageContentTests.cs`

use agent_framework_types::{Content, UsageDetails};
use serde_json::{Value, from_value, json};

use crate::support::is_content;

fn saved() -> Value {
    json!({
        "type": "usage",
        "usage_details": {
            "input_token_count": 10,
            "output_token_count": 20,
            "total_token_count": 30,
            "cache_read_input_token_count": 5,
            "reasoning_output_token_count": 8,
        },
    })
}

fn usage() -> UsageDetails {
    UsageDetails::new()
        .with(UsageDetails::INPUT, 10)
        .with(UsageDetails::OUTPUT, 20)
        .with(UsageDetails::TOTAL, 30)
        .with(UsageDetails::CACHE_READ, 5)
        .with(UsageDetails::REASONING, 8)
}

#[test]
fn serialization_roundtrips() {
    is_content(Content::usage(usage()), saved());
}

#[test]
fn json_deserialization_known_payload() {
    let read: Content = from_value(saved()).unwrap();
    assert_eq!(read.as_usage(), Some(&usage()));
}
