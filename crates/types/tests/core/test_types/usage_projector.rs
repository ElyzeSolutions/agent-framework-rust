//! The usage of several inner streams as one.

use agent_framework_types::{
    ChatResponse, ChatResponseUpdate, Content, CumulativeUsageProjector, MergeMode, UsageDetails,
};

const APPEND: MergeMode = MergeMode::Append;
const REPLACE: MergeMode = MergeMode::Replace;

fn project(
    projector: &mut CumulativeUsageProjector,
    usage: UsageDetails,
    mode: MergeMode,
) -> ChatResponseUpdate {
    let content = Content::usage(usage).with_merge_mode(mode);
    let mut update = ChatResponseUpdate::new(vec![content]);
    projector.project(&mut update.contents);
    update
}

fn input(count: i64) -> UsageDetails {
    UsageDetails::new().with(UsageDetails::INPUT, count)
}

fn counts(input: i64, output: i64, total: impl Into<Option<i64>>) -> UsageDetails {
    UsageDetails::new()
        .with(UsageDetails::INPUT, input)
        .with(UsageDetails::OUTPUT, output)
        .with(UsageDetails::TOTAL, total)
}

fn seen(update: &ChatResponseUpdate) -> (Option<MergeMode>, &UsageDetails) {
    (
        update.contents[0].merge_mode,
        update.contents[0].as_usage().unwrap(),
    )
}

/// What a budget counts: the total, or input and output when the total is not known.
fn tokens(usage: &UsageDetails) -> Option<i64> {
    let parts = || Some(usage.get(UsageDetails::INPUT)? + usage.get(UsageDetails::OUTPUT)?);
    usage.get(UsageDetails::TOTAL).or_else(parts)
}

#[test]
fn test_cumulative_usage_projector_replace_and_append_mixed_stream() {
    let mut projector = CumulativeUsageProjector::new();
    let first = project(&mut projector, input(10), REPLACE);
    projector.complete_inner_stream();
    let replace = project(&mut projector, input(20), REPLACE);
    let append = project(&mut projector, input(3), APPEND);
    assert_eq!(seen(&first), (Some(REPLACE), &input(10)));
    assert_eq!(seen(&replace), (Some(REPLACE), &input(30)));
    assert_eq!(seen(&append), (Some(REPLACE), &input(33)));

    projector.complete_inner_stream();
    let next = project(&mut projector, input(7), REPLACE);
    assert_eq!(seen(&next), (Some(REPLACE), &input(40)));
}

#[test]
fn test_cumulative_usage_projector_append_then_replace_preserves_replace_snapshot() {
    let mut projector = CumulativeUsageProjector::new();
    project(&mut projector, input(10), REPLACE);
    projector.complete_inner_stream();
    let append = project(&mut projector, input(5), APPEND);
    let replace = project(&mut projector, input(20), REPLACE);
    assert_eq!(seen(&append), (Some(REPLACE), &input(15)));
    assert_eq!(seen(&replace), (Some(REPLACE), &input(30)));
}

#[test]
fn test_cumulative_usage_projector_append_only_completion_then_replace() {
    let mut projector = CumulativeUsageProjector::new();
    let append = project(&mut projector, input(5), APPEND);
    assert_eq!(seen(&append), (Some(APPEND), &input(5)));
    projector.complete_inner_stream();
    let replace = project(&mut projector, input(20), REPLACE);
    assert_eq!(seen(&replace), (Some(REPLACE), &input(25)));
}

#[test]
fn test_cumulative_usage_projector_preserves_unreported_totals() {
    let cases = [
        (None, None, APPEND),
        (None, Some(22), APPEND),
        (Some(11), None, APPEND),
        (Some(11), None, REPLACE),
    ];
    for (first_total, second_total, mode) in cases {
        let mut projector = CumulativeUsageProjector::new();
        let first = project(&mut projector, counts(10, 1, first_total), APPEND);
        projector.complete_inner_stream();
        let second = project(&mut projector, counts(20, 2, second_total), mode);
        assert_eq!(seen(&second).0, Some(REPLACE));

        let usage = ChatResponse::from_updates([first, second])
            .unwrap()
            .usage_details
            .unwrap();
        assert_eq!(usage, counts(30, 3, None));
        assert_eq!(tokens(&usage), Some(33));
    }
}

#[test]
fn test_cumulative_usage_projector_preserves_unknown_total_after_replace_append() {
    let mut projector = CumulativeUsageProjector::new();
    let mut first = ChatResponseUpdate::new(vec![Content::usage(counts(10, 1, 11))]);
    projector.project(&mut first.contents);
    projector.complete_inner_stream();
    let replacement = project(&mut projector, counts(20, 2, 22), REPLACE);
    let append = project(&mut projector, counts(1, 1, None), APPEND);
    assert_eq!(seen(&replacement).1, &counts(30, 3, 33));
    assert_eq!(seen(&append), (Some(REPLACE), &counts(31, 4, None)));

    let response = ChatResponse::from_updates([first, replacement, append]).unwrap();
    let usage = response.usage_details.unwrap();
    assert_eq!(usage, counts(31, 4, None));
    assert_eq!(tokens(&usage), Some(35));
}
