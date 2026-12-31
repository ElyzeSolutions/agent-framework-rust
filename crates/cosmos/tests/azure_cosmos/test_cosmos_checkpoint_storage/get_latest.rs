//! The newest checkpoint of a workflow.

use super::*;

const MAY: &str = "2025-05-01T00:00:00+00:00";
const JUNE: &str = "2025-06-01T00:00:00+00:00";
const JULY: &str = "2025-07-01T00:00:00+00:00";

async fn latest(storage: &CosmosCheckpointStorage) -> Option<String> {
    let latest = storage.latest(WORKFLOW).await.unwrap();
    latest.map(|one| one.checkpoint_id)
}

#[tokio::test]
async fn test_get_latest_returns_latest_checkpoint() {
    let fake = Fake::new();
    let storage = storage(&fake);
    put(
        &fake,
        &[at("cp-latest", None, JUNE), at("cp-old", None, MAY)],
    );
    assert_eq!(latest(&storage).await.as_deref(), Some("cp-latest"));
}

#[tokio::test]
async fn test_get_latest_returns_none_when_empty() {
    assert_eq!(latest(&storage(&Fake::new())).await, None);
}

#[tokio::test]
async fn test_get_latest_reads_the_newest_rows_with_one_ordered_query() {
    let fake = Fake::new();
    let storage = storage(&fake);
    put(&fake, &[at("cp-latest", None, JUNE)]);
    latest(&storage).await.unwrap();
    let queries = fake.queries();
    assert_eq!(queries.len(), 1);
    let text = queries[0].query();
    assert!(text.contains("ORDER BY c.timestamp DESC"), "{text}");
    assert!(!text.contains("MAX("), "{text}");
    let parameters = json!([{ "name": "@workflow_name", "value": WORKFLOW }]);
    assert_eq!(queries[0].body["parameters"], parameters);
    assert_eq!(queries[0].partition(), json!([WORKFLOW]));
}

/// Python stops in the middle of a page. Here the query names how many documents it wants at most.
#[tokio::test]
async fn test_get_latest_stops_reading_at_the_first_older_checkpoint() {
    let fake = Fake::new();
    let storage = storage(&fake);
    put(
        &fake,
        &[at("parent", None, JUNE), at("child", Some("parent"), JUNE)],
    );
    for index in 0..100 {
        put(&fake, &[at(&format!("older-{index}"), None, MAY)]);
    }
    assert_eq!(latest(&storage).await.as_deref(), Some("child"));
    let queries = fake.queries();
    assert_eq!(queries.len(), 1);
    assert!(queries[0].query().starts_with("SELECT TOP 10 * FROM"));
}

#[tokio::test]
async fn test_get_latest_is_not_pinned_to_a_stale_timestamp_by_a_concurrent_save() {
    let fake = Fake::new();
    let storage = storage(&fake);
    put(
        &fake,
        &[at("cp-1", None, MAY), at("cp-2", Some("cp-1"), JUNE)],
    );
    let save = |fake: &Fake| put(fake, &[at("cp-3", Some("cp-2"), JULY)]);
    fake.trouble(Seen::is_query, Trouble::After(Box::new(save)));
    // The first call answers from the one query that it made before the save.
    assert_eq!(latest(&storage).await.as_deref(), Some("cp-2"));
    assert_eq!(fake.queries().len(), 1);
    assert_eq!(latest(&storage).await.as_deref(), Some("cp-3"));
}

#[tokio::test]
async fn test_get_latest_falls_back_to_older_checkpoints_when_the_newest_is_deleted_concurrently() {
    let fake = Fake::new();
    let storage = storage(&fake);
    put(
        &fake,
        &[at("cp-1", None, MAY), at("cp-2", Some("cp-1"), JUNE)],
    );
    let delete = |fake: &Fake| fake.remove(TABLE, |one| one["checkpoint_id"] == "cp-2");
    fake.trouble(Seen::is_query, Trouble::After(Box::new(delete)));
    assert_eq!(latest(&storage).await.as_deref(), Some("cp-2"));
    assert_eq!(fake.queries().len(), 1);
    assert_eq!(latest(&storage).await.as_deref(), Some("cp-1"));
}

#[tokio::test]
async fn test_get_latest_resolves_timestamp_ties_through_lineage() {
    let family = [
        at("parent", None, JUNE),
        at("child", Some("parent"), JUNE),
        at("grandchild", Some("child"), JUNE),
    ];
    let mut reversed = family.clone();
    reversed.reverse();
    for order in [family, reversed] {
        let fake = Fake::new();
        let storage = storage(&fake);
        put(&fake, &order);
        assert_eq!(latest(&storage).await.as_deref(), Some("grandchild"));
    }
}

#[tokio::test]
async fn test_get_latest_breaks_ties_between_unsuperseded_checkpoints_by_id() {
    let leaf = |id| at(id, Some("parent"), JUNE);
    for order in [["leaf-a", "leaf-b"], ["leaf-b", "leaf-a"]] {
        let fake = Fake::new();
        let storage = storage(&fake);
        put(&fake, &order.map(leaf));
        assert_eq!(latest(&storage).await.as_deref(), Some("leaf-b"));
    }
}
