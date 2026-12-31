//! The sum of the tokens of two model calls.

use agent_framework_types::UsageDetails;

/// The counts that .NET has as fields, with the names of this framework or of the provider.
const NAMES: [&str; 9] = [
    UsageDetails::INPUT,
    UsageDetails::OUTPUT,
    UsageDetails::TOTAL,
    UsageDetails::CACHE_READ,
    UsageDetails::REASONING,
    "input_audio_token_count",
    "input_text_token_count",
    "output_audio_token_count",
    "output_text_token_count",
];

fn counts(start: i64) -> UsageDetails {
    NAMES.into_iter().zip((1..).map(|n| n * start)).collect()
}

#[test]
fn combine_sums_all_strongly_typed_counters() {
    let mut sum = counts(1);
    sum += &counts(10);
    assert_eq!(sum, counts(11));
}

#[test]
fn combine_one_side_only_reports_extra_counters_preserves_them() {
    let mut sum = UsageDetails::new().with(UsageDetails::INPUT, 5);
    let more = UsageDetails::new()
        .with(UsageDetails::INPUT, 6)
        .with(UsageDetails::CACHE_READ, 3)
        .with(UsageDetails::REASONING, 4);
    sum += &more;
    assert_eq!(sum, more.with(UsageDetails::INPUT, 11));
}
