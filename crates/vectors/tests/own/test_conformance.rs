//! The suite for stores: the store in memory passes, and a store with a mistake does not.

use agent_framework_types::Result;
use agent_framework_vectors::InMemoryStore;
use agent_framework_vectors::conformance::{MARKER, Outcome, Report, Suite, check_translation};
use agent_framework_vectors::store::{Condition, Test};

use crate::faulty::{Fault, FaultyStore};

fn failed(report: &Report) -> Vec<&str> {
    report.failures().map(|(name, _)| name).collect()
}

#[tokio::test]
async fn the_store_in_memory_follows_the_contract() {
    let report = Suite::new().run(&InMemoryStore::new()).await;
    println!("{report}");
    report.assert();
}

/// Each mistake must turn at least this check red.
#[tokio::test]
async fn a_store_with_a_mistake_does_not_pass() {
    let cases = [
        (Fault::NoFilter, "filters"),
        (Fault::NoFilter, "filter_groups"),
        (Fault::NoFilter, "search_filter"),
        (Fault::FilterAfterTop, "search_filter"),
        (Fault::NoThreshold, "search_threshold"),
        (Fault::KeysReversed, "order_of_keys"),
        (Fault::NoSkip, "pages"),
        (Fault::NoOrder, "list_order"),
        (Fault::OptionsIgnored, "unknown_options"),
        (Fault::OneRequest, "big_batch"),
        (Fault::OtherScore, "metrics"),
        (Fault::BadEscape, "hostile_values"),
        (Fault::BadEscape, "hostile_keys"),
        (Fault::NoDelete, "delete"),
        (Fault::AlwaysThere, "life_cycle"),
    ];
    for (fault, check) in cases {
        let store = InMemoryStore::new();
        let report = Suite::new().run(&FaultyStore { store, fault }).await;
        let failed = failed(&report);
        assert!(failed.contains(&check), "{fault:?}: only {failed:?} failed");
    }
}

#[tokio::test]
async fn a_check_goes_away_only_with_its_right_name() {
    let store = FaultyStore {
        store: InMemoryStore::new(),
        fault: Fault::NoThreshold,
    };
    let report = Suite::new()
        .skip("search_threshold", "The service has no limit.")
        .run(&store)
        .await;
    report.assert();
    let skipped = Outcome::Skipped("The service has no limit.".to_owned());
    let skipped = ("search_threshold".to_owned(), skipped);
    assert!(report.outcomes.contains(&skipped));

    let report = Suite::new()
        .skip("search_treshold", "")
        .run(&InMemoryStore::new())
        .await;
    assert_eq!(failed(&report), ["search_treshold"]);
}

/// Writes a condition as SQL. `value` says what stands in the place of a value.
fn to_sql(condition: &Condition, value: &dyn Fn(&str) -> String) -> Result<String> {
    let group = |parts: &[Condition], word: &str| -> Result<String> {
        let parts: Result<Vec<_>> = parts.iter().map(|part| to_sql(part, value)).collect();
        Ok(format!("({})", parts?.join(word)))
    };
    let condition = match condition {
        Condition::And(parts) => return group(parts, " AND "),
        Condition::Or(parts) => return group(parts, " OR "),
        Condition::Not(part) => return Ok(format!("NOT {}", to_sql(part, value)?)),
        Condition::Field(condition) => condition,
    };
    let column = condition.storage_name();
    match &condition.test {
        Test::Eq(wanted) => Ok(format!("{column} = {}", value(&wanted.to_string()))),
        Test::StartsWith(text) => Ok(format!("{column} LIKE {}", value(text))),
        other => Err(other.unsupported("this small store")),
    }
}

#[test]
fn a_value_in_the_query_text_is_found_without_a_database() {
    let good = check_translation(|condition| to_sql(condition, &|_| "$1".to_owned())).unwrap();
    good.assert();
    let passed = |report: &Report| {
        let passed = report.outcomes.iter();
        passed.filter(|(_, one)| *one == Outcome::Passed).count()
    };
    // `eq` on two fields, and `starts_with`. The store refuses all others, which is allowed.
    assert_eq!(passed(&good), 3);

    let quoted = |text: &str| format!("'{}'", text.replace('\'', "''"));
    let bad = check_translation(|condition| to_sql(condition, &quoted)).unwrap();
    assert_eq!(passed(&bad), 0);
    let failures: Vec<_> = bad.failures().collect();
    assert_eq!(failures.len(), 3);
    assert!(failures.iter().all(|(_, text)| text.contains(MARKER)));
}
