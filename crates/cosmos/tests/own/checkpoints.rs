//! Checkpoints that a storage gives back unchanged, and that no other person sees.

use std::sync::Arc;

use agent_framework_core::types::ErrorKind;
use agent_framework_cosmos::{
    CosmosCheckpointStorage, CosmosCheckpointStorageBuilder, DataOwner, Environment,
};
use agent_framework_workflows::{
    CheckpointStorage, Context, Executor, Workflow, WorkflowBuilder, WorkflowCheckpoint,
};
use serde_json::{Value, json};

use crate::support::{Fake, Seen, Trouble};

fn builder(fake: &Fake) -> CosmosCheckpointStorageBuilder {
    let builder = CosmosCheckpointStorage::builder().client(fake.client());
    let builder = builder.environment(Environment::empty());
    builder.database("db1").container("checkpoints")
}

fn owner(user: &str) -> DataOwner {
    DataOwner::new("t", user)
}

fn checkpoint(workflow: &str, id: &str) -> WorkflowCheckpoint {
    let mut one = WorkflowCheckpoint::new(workflow, "graph");
    one.checkpoint_id = id.into();
    one
}

fn with_state(value: Value) -> WorkflowCheckpoint {
    let mut one = checkpoint("wf", "cp");
    one.state.insert("value".into(), value);
    one
}

#[tokio::test]
async fn another_person_never_sees_a_checkpoint() {
    let fake = Fake::new();
    let ann = builder(&fake).owner(owner("ann")).build().unwrap();
    let bob = ann.for_owner(owner("bob")).unwrap();
    let mut secret = checkpoint("wf", "cp-1");
    secret.state.insert("secret".into(), json!("of ann"));
    ann.save(&secret).await.unwrap();
    let mut next = checkpoint("wf", "cp-2");
    next.previous_checkpoint_id = Some("cp-1".into());
    ann.save(&next).await.unwrap();

    // A guessed id and a known name of a workflow find nothing.
    let error = bob.load("cp-1").await.unwrap_err();
    assert!(error.message().contains("No checkpoint found"), "{error}");
    assert_eq!(bob.list("wf").await.unwrap().len(), 0);
    assert_eq!(bob.list_ids("wf").await.unwrap().len(), 0);
    assert_eq!(bob.ids_after("wf", "cp-1").await.unwrap().len(), 0);
    assert!(bob.latest("wf").await.unwrap().is_none());
    assert!(!bob.delete("cp-1").await.unwrap());

    // The same id of two people is no conflict, and nobody writes over the other one.
    let mut own = checkpoint("wf", "cp-1");
    own.state.insert("secret".into(), json!("of bob"));
    bob.save(&own).await.unwrap();
    let secret_of = async |storage: &CosmosCheckpointStorage| {
        storage.load("cp-1").await.unwrap().state["secret"].clone()
    };
    assert_eq!(secret_of(&ann).await, "of ann");
    assert_eq!(secret_of(&bob).await, "of bob");
    assert!(bob.delete("cp-1").await.unwrap());
    assert_eq!(secret_of(&ann).await, "of ann");

    // Another tenant with the same name of a person is another person.
    let other = DataOwner::new("t2", "ann");
    let other = ann.for_owner(other).unwrap();
    other.load("cp-1").await.unwrap_err();

    // Each request names the owner, in the partition or in the condition.
    for seen in fake.queries() {
        assert!(seen.query().contains(" AND c.tenant_id = @tenant_id"));
        assert!(seen.query().contains(" AND c.user_id = @user_id"));
        assert!(seen.partition().as_array().is_none_or(|key| key.len() == 3));
    }
    for seen in fake.batches() {
        assert_eq!(seen.partition().as_array().unwrap().len(), 3);
    }
}

/// The same container by mistake: a storage without an owner has no key to it, and it does not find the ids either.
#[tokio::test]
async fn a_storage_without_an_owner_does_not_see_the_ones_of_people() {
    let fake = Fake::new();
    let container = fake.table("shared", &["/tenant_id", "/user_id", "/workflow_name"]);
    let shared = || CosmosCheckpointStorage::builder().in_container(Arc::clone(&container));
    let ann = shared().owner(owner("ann")).build().unwrap();
    ann.save(&checkpoint("wf", "cp-1")).await.unwrap();
    let open = shared().build().unwrap();
    open.load("cp-1").await.unwrap_err();
    assert!(!open.delete("cp-1").await.unwrap());
    assert_eq!(open.list("wf").await.unwrap().len(), 0);
    ann.load("cp-1").await.unwrap();
}

#[tokio::test]
async fn an_owner_needs_both_parts_and_a_storage_with_owners() {
    let fake = Fake::new();
    let error = builder(&fake).owner(owner(" ")).build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let ann = builder(&fake).owner(owner("ann")).build().unwrap();
    ann.for_owner(owner("")).unwrap_err();
    let open = builder(&fake).build().unwrap();
    let error = open.for_owner(owner("ann")).unwrap_err();
    assert!(error.message().contains("without an owner"), "{error}");

    // The container of a storage without owners has another form.
    open.list_ids("wf").await.unwrap();
    let error = ann.list_ids("wf").await.unwrap_err();
    assert!(error.message().contains("another partition key"), "{error}");
}

/// The service keeps numbers with 53 bits and writes `1.0` as `1`.
#[tokio::test]
async fn numbers_come_back_unchanged() {
    let fake = Fake::new();
    let storage = builder(&fake).build().unwrap();
    let value = json!({
        "whole": [u64::MAX, i64::MIN, 9_007_199_254_740_993_i64, 9_007_199_254_740_992_i64, 0, -1],
        "parts": [1.0, -0.0, 0.1, 1e300, 5e-324, 0.1 + 0.2],
        "a/b~c": { "": 3.0 },
        "text": "9007199254740993",
    });
    storage.save(&with_state(value.clone())).await.unwrap();
    // The service really changes them.
    let stored = &fake.documents("checkpoints")[0]["state"]["value"];
    assert_ne!(*stored, value);
    let loaded = storage.load("cp").await.unwrap();
    assert_eq!(loaded.state["value"], value);
    let listed = storage.list("wf").await.unwrap();
    assert_eq!(listed[0].state["value"], value);
}

#[tokio::test]
async fn a_checkpoint_that_nobody_could_read_is_refused_before_a_request() {
    let nested = |depth: usize| (0..depth).fold(json!("end"), |inside, _| json!([inside]));
    let fake = Fake::new();
    let storage = builder(&fake).build().unwrap();
    // The checkpoint and its state are two more.
    let deep = with_state(nested(123));
    storage.save(&deep).await.unwrap();
    assert_eq!(storage.load("cp").await.unwrap().state, deep.state);
    fake.forget();

    let error = storage.save(&with_state(nested(124))).await.unwrap_err();
    assert!(error.message().contains("125 lists"), "{error}");
    let large = with_state("x".repeat(2 * 1024 * 1024).into());
    let error = storage.save(&large).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    assert!(error.message().contains("bytes"), "{error}");
    assert!(fake.seen().is_empty());
    assert_eq!(storage.load("cp").await.unwrap().state, deep.state);
}

/// The service takes no `/`, `\`, `?` or `#` in the id of a document.
#[tokio::test]
async fn strange_names_and_ids_stay_apart() {
    let fake = Fake::new();
    let storage = builder(&fake).build().unwrap();
    let long = "l".repeat(2000);
    let names = [
        "a/b", "a?b", "a#b", "a\\b", "a b ", "a\nb", "' OR 1=1", &long,
    ];
    for name in names {
        storage.save(&checkpoint(name, name)).await.unwrap();
        // The same checkpoint again is the same document.
        storage.save(&checkpoint(name, name)).await.unwrap();
    }
    // Both would have the same id if the names were only put together.
    storage.save(&checkpoint("x/", "y_z")).await.unwrap();
    storage.save(&checkpoint("x/_y", "z")).await.unwrap();
    for name in names {
        assert_eq!(storage.load(name).await.unwrap().workflow_name, name);
        assert_eq!(storage.list_ids(name).await.unwrap(), [name]);
    }
    let documents = fake.documents("checkpoints");
    assert_eq!(documents.len(), names.len() + 2);
    for document in &documents {
        let id = document["id"].as_str().unwrap();
        assert!(!id.contains(['/', '\\', '?', '#', '\n']), "{id}");
        assert!(id.len() <= 1023 && !id.ends_with(' '), "{id}");
    }
    let ids: std::collections::BTreeSet<_> =
        documents.iter().map(|one| one["id"].as_str()).collect();
    assert_eq!(ids.len(), documents.len());
}

#[tokio::test(start_paused = true)]
async fn a_lost_answer_does_not_lose_or_repeat_a_checkpoint() {
    let fake = Fake::new();
    let storage = builder(&fake).build().unwrap();
    fake.trouble(Seen::is_batch, Trouble::LostAnswer);
    storage.save(&checkpoint("wf", "cp-1")).await.unwrap();
    fake.trouble(Seen::is_batch, Trouble::LostRequest);
    storage.save(&checkpoint("wf", "cp-2")).await.unwrap();
    assert_eq!(storage.list_ids("wf").await.unwrap().len(), 2);
    fake.trouble(Seen::is_batch, Trouble::LostAnswer);
    assert!(storage.delete("cp-1").await.unwrap());
    assert_eq!(storage.list_ids("wf").await.unwrap(), ["cp-2"]);

    // It does not try forever.
    for _ in 0..20 {
        fake.trouble(Seen::is_batch, Trouble::LostRequest);
    }
    let error = storage.save(&checkpoint("wf", "cp-3")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
}

/// Python deletes one of them, and nobody knows which one.
#[tokio::test]
async fn an_id_of_two_workflows_deletes_nothing() {
    let fake = Fake::new();
    let storage = builder(&fake).build().unwrap();
    storage.save(&checkpoint("a", "same")).await.unwrap();
    storage.save(&checkpoint("b", "same")).await.unwrap();
    let error = storage.delete("same").await.unwrap_err();
    assert!(error.message().contains("Multiple checkpoints"), "{error}");
    assert_eq!(fake.documents("checkpoints").len(), 2);
}

#[tokio::test]
async fn many_checkpoints_with_one_time_still_have_a_newest_one() {
    let fake = Fake::new();
    let storage = builder(&fake).build().unwrap();
    for index in 0..95 {
        let mut one = checkpoint("wf", &format!("cp-{index:02}"));
        one.previous_checkpoint_id = (index > 0).then(|| format!("cp-{:02}", index - 1));
        one.timestamp = "2025-01-01T00:00:00+00:00".into();
        storage.save(&one).await.unwrap();
    }
    let latest = storage.latest("wf").await.unwrap().unwrap();
    assert_eq!(latest.checkpoint_id, "cp-94");
}

#[tokio::test]
async fn a_closed_storage_is_closed_for_each_person() {
    let fake = Fake::new();
    let ann = builder(&fake).owner(owner("ann")).build().unwrap();
    let bob = ann.for_owner(owner("bob")).unwrap();
    ann.close().await;
    let error = bob.list_ids("wf").await.unwrap_err();
    assert!(error.message().contains("closed"), "{error}");
}

fn counting(storage: Arc<dyn CheckpointStorage>) -> Workflow {
    let start = |text: String, ctx: Context<String>| async move {
        ctx.send(text + "-start");
        Ok(())
    };
    let start = Executor::function("start", start).unwrap();
    let end = |text: String, ctx: Context<(), String>| async move {
        ctx.output(text + "-end");
        Ok(())
    };
    let end = Executor::function("end", end).unwrap();
    let build = WorkflowBuilder::new(&start).name("counting");
    build
        .checkpoints(storage)
        .edge(&start, end)
        .build()
        .unwrap()
}

#[tokio::test]
async fn a_workflow_goes_on_in_another_process() {
    let fake = Fake::new();
    let storage = || builder(&fake).owner(owner("ann")).build().unwrap();
    let first = counting(Arc::new(storage()));
    let result = first.run("go".to_owned()).await.unwrap();
    assert_eq!(result.outputs::<String>()[0], "go-start-end");

    let mut all = storage().list("counting").await.unwrap();
    all.sort_by_key(|one| one.iteration_count);
    let before_the_end = &all[all.len() - 2];
    assert!(!before_the_end.messages.is_empty());
    let again = counting(Arc::new(storage()));
    let result = again.resume().checkpoint(&before_the_end.checkpoint_id);
    let result = result.await.unwrap();
    assert_eq!(result.outputs::<String>()[0], "go-start-end");
}

fn at(id: &str, timestamp: &str) -> WorkflowCheckpoint {
    let mut one = checkpoint("wf", id);
    one.previous_checkpoint_id = Some("root".into());
    one.timestamp = timestamp.into();
    one
}

async fn saved(all: &[WorkflowCheckpoint]) -> CosmosCheckpointStorage {
    let storage = builder(&Fake::new()).build().unwrap();
    for one in all {
        storage.save(one).await.unwrap();
    }
    storage
}

/// The service sorts texts, and the text of a later time can come first.
#[tokio::test]
async fn the_time_counts_and_not_its_text() {
    let storage = saved(&[
        at("second", "2027-01-01T12:00:00.500Z"),
        at("first", "2027-01-01T12:00:00Z"),
        // 10:00 and 13:00 in UTC.
        at("east", "2027-01-01T20:00:00+10:00"),
        at("west", "2027-01-01T05:00:00-08:00"),
    ])
    .await;
    let order = ["east", "first", "second", "west"];
    let latest = storage.latest("wf").await.unwrap().unwrap();
    assert_eq!(latest.checkpoint_id, "west");
    assert_eq!(storage.list_ids("wf").await.unwrap(), order);
    assert_eq!(storage.ids_after("wf", "root").await.unwrap(), order);
    let all = storage.list("wf").await.unwrap();
    let ids: Vec<_> = all.iter().map(|one| &*one.checkpoint_id).collect();
    assert_eq!(ids, order);
}

#[tokio::test]
async fn the_newest_time_is_found_behind_many_others() {
    // All of them are before 04:00 in UTC, and their texts come first.
    let mut all: Vec<_> = (10..60)
        .map(|minute| {
            let time = format!("2027-01-02T13:{minute}:00+10:00");
            at(&format!("east-{minute}"), &time)
        })
        .collect();
    all.push(at("old", "2026-12-01T00:00:00Z"));
    all.push(at("newest", "2027-01-02T04:00:00+00:00"));
    let storage = saved(&all).await;
    let latest = storage.latest("wf").await.unwrap().unwrap();
    assert_eq!(latest.checkpoint_id, "newest");

    // A time that does not exist is older than each real one.
    all.extend((10..30).map(|index| at(&format!("wrong-{index}"), "2027-02-30T00:00:00Z")));
    let storage = saved(&all).await;
    let latest = storage.latest("wf").await.unwrap().unwrap();
    assert_eq!(latest.checkpoint_id, "newest");
}

/// The times that this framework writes have one form. Then one small question is enough to know that no other form hides a newer one.
#[tokio::test]
async fn many_checkpoints_of_one_day_are_not_all_read() {
    let fake = Fake::new();
    let storage = builder(&fake).build().unwrap();
    for minute in 10..60 {
        let time = format!("2027-01-02T13:{minute}:00.000001+00:00");
        let one = at(&format!("cp-{minute}"), &time);
        storage.save(&one).await.unwrap();
    }
    fake.forget();
    let latest = storage.latest("wf").await.unwrap().unwrap();
    assert_eq!(latest.checkpoint_id, "cp-59");
    let queries = fake.queries();
    let queries: Vec<_> = queries.iter().map(Seen::query).collect();
    assert_eq!(queries.len(), 2, "{queries:?}");
    assert!(queries[0].starts_with("SELECT TOP 10 * FROM"));
    assert!(queries[1].starts_with("SELECT TOP 1 c.id FROM"));
}
