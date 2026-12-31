//! Checks with an expected output.

use std::collections::BTreeSet;

use super::*;

fn is_expected(item: &EvalItem) -> bool {
    Some(item.response().trim()) == item.expected_output.as_deref().map(str::trim)
}

#[tokio::test]
async fn test_exact_match() {
    for (response, passes) in [("42", true), ("43", false)] {
        let item = item_of("Q", response).with_expected_output("42");
        let check = Check::new("exact_match", is_expected);
        assert_eq!(run(check, &item).await.passed, passes);
    }
}

/// In Python it is an empty text. Here a check sees that there is none.
#[tokio::test]
async fn test_expected_output_defaults_to_empty() {
    let check = Check::new("check_expected", |item| item.expected_output.is_none());
    assert!(run(check, &weather_item()).await.passed);
}

#[tokio::test]
async fn test_similarity_score() {
    let check = Check::new("word_overlap", |item| {
        let words =
            |text: &str| -> BTreeSet<_> { text.split_whitespace().map(str::to_owned).collect() };
        let expected = words(item.expected_output.as_deref().unwrap_or_default());
        let common = words(&item.response()).intersection(&expected).count();
        let share = |count: usize| f64::from(u32::try_from(count).unwrap());
        share(common) / share(expected.len())
    });
    let item = item_of("Q", "sunny warm day").with_expected_output("warm sunny afternoon");
    assert!(run(check, &item).await.passed);
}
