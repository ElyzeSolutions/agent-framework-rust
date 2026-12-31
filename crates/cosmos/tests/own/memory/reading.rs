//! Search, procedures, summaries, and the containers.

use agent_framework_cosmos::{MemoryClient, MemoryKind, MemorySearch};
use serde_json::{Value, json};

use super::{store, vector};
use crate::support::Fake;

fn search(user: &str, kinds: &[MemoryKind]) -> MemorySearch {
    MemorySearch {
        text: "Which food?".into(),
        user_id: user.into(),
        top_k: 2,
        kinds: kinds.to_vec(),
        min_confidence: 0.7,
    }
}

fn memory(user: &str, thread: &str, text: &str) -> Value {
    json!({
        "id": text, "user_id": user, "thread_id": thread, "type": "fact", "content": text,
        "confidence": 0.9, "embedding": vector(text),
    })
}

fn with(mut document: Value, name: &str, value: Value) -> Value {
    document[name] = value;
    document
}

async fn texts(store: &impl MemoryClient, search: MemorySearch) -> Vec<String> {
    let found = store.search(&search).await.unwrap();
    found.into_iter().map(|memory| memory.content).collect()
}

#[tokio::test]
async fn a_search_finds_the_best_memories_of_all_conversations_of_one_person() {
    for parts in [1, 4] {
        let fake = Fake::new();
        fake.set_parts(parts);
        let store = store(&fake).await;
        let put = |document| fake.put("memories", document);
        put(memory("ann", "t1", "a walk"));
        put(memory("ann", "t2", "good food"));
        put(memory("ann", "t3", "more food"));
        put(memory("ann", "t4", "a train"));
        put(memory("bob", "t2", "secret food of bob"));
        put(with(
            memory("ann", "t5", "old food"),
            "superseded_by",
            json!("good food"),
        ));
        put(with(
            memory("ann", "t5", "maybe food"),
            "confidence",
            json!(0.5),
        ));
        put(with(
            memory("ann", "t5", "a day with food"),
            "type",
            json!("episodic"),
        ));

        let mut found = texts(&store, search("ann", &[MemoryKind::Fact])).await;
        found.sort();
        assert_eq!(found, ["good food", "more food"]);
        assert_eq!(
            texts(&store, search("bob", &[])).await,
            ["secret food of bob"]
        );
        let episodes = search("ann", &[MemoryKind::Episodic]);
        assert_eq!(texts(&store, episodes).await, ["a day with food"]);
        assert_eq!(texts(&store, search("' OR 1=1 --", &[])).await.len(), 0);
    }
}

#[tokio::test]
async fn procedures_have_the_text_of_the_toolkit() {
    let fake = Fake::new();
    let store = store(&fake).await;
    let procedure = |id: &str, user: &str, fields: Value| {
        let mut document = json!({
            "id": id, "user_id": user, "thread_id": "__procedures__", "type": "procedural",
            "status": "active", "name": id,
        });
        for (name, value) in fields.as_object().unwrap() {
            document[name] = value.clone();
        }
        fake.put("memories", document);
    };
    let rule = json!({
        "procedure_kind": "behavioral_policy", "scope_type": "user", "summary": "Be short.",
        "priority": 1,
    });
    procedure("Short", "ann", rule.clone());
    procedure("Bob", "bob", rule.clone());
    procedure(
        "Gone",
        "ann",
        with(rule.clone(), "status", json!("retired")),
    );
    procedure("Safe", "ann", with(rule, "priority", json!("7")));
    let steps = json!([
        { "sequence": 2, "instruction": "Watch the log" },
        { "sequence": 1, "instruction": "Run the tests" },
    ]);
    let work = json!({
        "procedure_kind": "workflow", "activation_conditions": ["deploy the application"],
        "content": "How a release works", "steps": steps,
    });
    procedure("Release", "ann", work.clone());
    // Only a stop word is the same.
    procedure(
        "Cook",
        "ann",
        with(work, "activation_conditions", json!(["cook the dinner"])),
    );

    let text = store
        .procedural_context("ann", "Please deploy the app")
        .await
        .unwrap();
    assert_eq!(
        text,
        "# Learned procedures\n\n\
         ## Behavioral policies\n\
         - Safe: Be short.\n\
         - Short: Be short.\n\n\
         ## Task procedures\n\
         ### Release\n\
         Summary: How a release works\n\
         1. Run the tests\n\
         2. Watch the log"
    );
    assert_eq!(store.procedural_context("eve", "deploy").await.unwrap(), "");
}

#[tokio::test]
async fn a_summary_belongs_to_one_person() {
    let fake = Fake::new();
    let store = store(&fake).await;
    for user in ["ann", "bob"] {
        let document = json!({
            "id": format!("user_summary_{user}"), "user_id": user,
            "thread_id": "__user_summary__", "content": format!("About {user}"),
        });
        fake.put("memories_summaries", document);
    }
    let summary = store.user_summary("ann").await.unwrap();
    assert_eq!(summary.as_deref(), Some("About ann"));
    assert_eq!(store.user_summary("eve").await.unwrap(), None);
    // The question goes to the partition of the person only.
    assert_eq!(
        fake.queries()[0].partition(),
        json!(["ann", "__user_summary__"])
    );
}

#[tokio::test]
async fn new_containers_can_search_by_meaning() {
    let fake = Fake::new();
    let store = store(&fake).await;
    // A second start finds them.
    store.create_memory_store().await.unwrap();
    let names = [
        "counter",
        "leases",
        "memories",
        "memories_summaries",
        "memories_turns",
    ];
    assert_eq!(fake.tables(), names);
    let memories = fake.spec("memories");
    assert_eq!(
        memories["partitionKey"]["paths"],
        json!(["/user_id", "/thread_id"])
    );
    assert_eq!(memories["partitionKey"]["kind"], "MultiHash");
    let vectors = &memories["vectorEmbeddingPolicy"]["vectorEmbeddings"][0];
    assert_eq!(
        (&vectors["path"], &vectors["dimensions"]),
        (&json!("/embedding"), &json!(2))
    );
    assert_eq!(memories["defaultTtl"], -1);
    assert_eq!(fake.spec("memories_turns")["defaultTtl"], 2_592_000);
    assert_eq!(fake.spec("leases")["partitionKey"]["paths"], json!(["/id"]));
}
