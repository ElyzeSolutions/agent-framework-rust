//! Tests of Microsoft for .NET, for behavior that no Python test covers. Each one keeps its name in snake case.
#![cfg(test)]

mod agent_response_tests;
mod agent_response_update_extensions_tests;
mod agent_response_update_tests;
mod usage_aggregator_tests;

use agent_framework_types::{Content, ContinuationToken, JsonMap};
use serde_json::{Value, json};

/// The date of the .NET tests.
const DATE: &str = "2022-01-01T00:00:00+00:00";

fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

fn token() -> ContinuationToken {
    ContinuationToken(map(json!({"bytes": [1, 2, 3]})))
}

fn picture() -> Content {
    Content::uri("data:image/png;base64,aGVsbG8=", None).unwrap()
}
