//! `UsageDetailsTests.cs`

use agent_framework_types::UsageDetails;
use serde_json::json;

use crate::support::is_saved;

#[test]
fn add_with_null_values_handles_correctly() {
    let mut usage = UsageDetails::new().with(UsageDetails::INPUT, 10);
    usage += &UsageDetails::new().with(UsageDetails::OUTPUT, 25);
    assert_eq!(usage.get(UsageDetails::INPUT), Some(10));
    assert_eq!(usage.get(UsageDetails::OUTPUT), Some(25));
    assert!(!usage.contains(UsageDetails::TOTAL));
    assert!(!usage.contains(UsageDetails::CACHE_READ));
}

#[test]
fn serialization_with_null_properties_roundtrips() {
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, 10)
        .with(UsageDetails::OUTPUT, 20);
    is_saved(
        &usage,
        &json!({"input_token_count": 10, "output_token_count": 20}),
    );
}
