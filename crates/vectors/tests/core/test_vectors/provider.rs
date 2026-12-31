//! The tools of a collection for an agent.

use agent_framework_core::{ContextProvider, Tool, Turn};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::embedding::EmbeddingOptions;
use agent_framework_vectors::providers::CollectionProvider;
use agent_framework_vectors::tools::{SearchTool, UpsertTool};
use agent_framework_vectors::{Collection, Filter, InMemoryStore, UpsertOptions};
use serde_json::json;

use crate::support::{FakeEmbedder, FakeStore, Record, assert_error, call, call_error, definition};

fn approvals(provider: &CollectionProvider) -> Vec<(&str, bool)> {
    let tools = provider.tools().iter();
    tools
        .map(|tool| (tool.name(), tool.spec().needs_approval))
        .collect()
}

fn tool<'a>(provider: &'a CollectionProvider, name: &str) -> &'a Tool {
    provider
        .tools()
        .iter()
        .find(|tool| tool.name() == name)
        .unwrap()
}

#[test]
fn test_vector_collection_context_provider_configures_tools_and_approvals() {
    let collection = FakeStore::new()
        .records()
        .with_embedder(FakeEmbedder::new());
    let provider = CollectionProvider::builder(&collection, None)
        .upsert(|tool| tool.needs_approval(false))
        .build()
        .unwrap();
    let expected = [
        ("upsert", false),
        ("get", false),
        ("delete", true),
        ("search", false),
    ];
    assert_eq!(approvals(&provider), expected);
    let mut instructions = provider.instructions().iter();
    assert!(instructions.any(|text| text.contains("get when record keys are known")));

    let provider = CollectionProvider::builder(&collection, None)
        .needs_approval(true)
        .build();
    assert!(
        approvals(&provider.unwrap())
            .iter()
            .all(|(_, needs)| *needs)
    );
}

#[tokio::test]
async fn test_vector_collection_context_provider_forwards_embedding_options() {
    let embedder = FakeEmbedder::new();
    let collection = FakeStore::new().records().with_embedder(embedder.clone());
    let task = |name: &str| EmbeddingOptions::new().with("task_type", name);
    let upsert = UpsertOptions::new().embedding(task("RETRIEVAL_DOCUMENT"));
    let provider = CollectionProvider::builder(&collection, None)
        .upsert(|tool| tool.options(upsert))
        .search(|tool| tool.embedding(task("RETRIEVAL_QUERY")))
        .build()
        .unwrap();
    let record = json!({"id": "one", "text": "body", "vector": "document"});
    call(tool(&provider, "upsert"), json!({"records": [record]}))
        .await
        .unwrap();
    assert_eq!(embedder.options(), task("RETRIEVAL_DOCUMENT").dimensions(2));
    call(tool(&provider, "search"), json!({"query": "find this"}))
        .await
        .unwrap();
    assert_eq!(embedder.options(), task("RETRIEVAL_QUERY").dimensions(2));
}

#[tokio::test]
async fn test_vector_collection_context_provider_adds_attributed_context() {
    let collection = FakeStore::new().records();
    let details = SearchTool::new(collection.clone())
        .name("search_details")
        .build()
        .unwrap();
    let provider = CollectionProvider::builder(&collection, None)
        .without_upsert()
        .without_get()
        .without_delete()
        .without_search()
        .tool(details)
        .build()
        .unwrap();
    let mut turn = Turn::default();
    provider.before_run(&mut turn).await.unwrap();
    let [tool] = &turn.tools[..] else {
        panic!("there is one tool");
    };
    assert_eq!(tool.name(), "search_details");
    assert_eq!(
        tool.spec().additional_properties["context_source"],
        provider.id()
    );
    let expected =
        "Use the available vector collection tools as the source of truth for stored records.";
    assert_eq!(provider.instructions(), [expected]);
    assert_eq!(turn.instructions.len(), 1);
}

#[test]
fn test_vector_collection_context_provider_validates_configuration() {
    let collection = FakeStore::new().records();
    let same = SearchTool::new(collection.clone()).build().unwrap();
    let built = CollectionProvider::builder(&collection, None)
        .tool(same)
        .build();
    assert_error(built, ErrorKind::InvalidValue, "tool names must be unique");
    let built = CollectionProvider::builder(&collection, None)
        .max_items(0)
        .build();
    assert_error(built, ErrorKind::InvalidValue, "greater than zero");
}

#[tokio::test]
async fn test_vector_collection_context_provider_enforces_scope_filter_on_read_tools() {
    let embedder = FakeEmbedder::new();
    let collection: Collection<Record> =
        Collection::open(&InMemoryStore::new(), None, definition()).unwrap();
    let collection = collection.with_embedder(embedder.clone());
    collection.ensure_exists().await.unwrap();
    let records = [
        Record::with_vector("one", "visible", &[1.0, 0.0]),
        Record::with_vector("two", "secret", &[0.0, 1.0]),
    ];
    collection
        .upsert_with(&records, &UpsertOptions::keep_vectors())
        .await
        .unwrap();
    let provider = CollectionProvider::builder(&collection, Filter::eq("id", "one"))
        .build()
        .unwrap();

    let batch = json!({"records": [
        {"id": "one", "text": "changed", "vector": "source"},
        {"id": "three", "text": "outside scope", "vector": "source"},
    ]});
    let (_, text) = call_error(tool(&provider, "upsert"), batch).await;
    assert!(text.contains("indexes 1"), "{text}");
    let read = collection.get(["one", "three"]).await.unwrap();
    assert_eq!(read, [Record::new("one", "visible")]);
    assert_eq!(embedder.call_count(), 0);

    // Only the store knows its own operators, so the tool cannot check a record against them.
    let native = Filter::new("id", "provider.native", "one");
    let built = UpsertTool::new(&collection).filter(native).build();
    assert_error(built, ErrorKind::Unsupported, "not supported");

    let both = json!({"keys": ["one", "two"]});
    let read = call(tool(&provider, "get"), both.clone()).await.unwrap();
    assert_eq!(read, json!({"records": [{"id": "one", "text": "visible"}]}));
    let search = tool(&provider, "search");
    let arguments = crate::support::object(json!({"query": "visible"}));
    let found = search.invoke(arguments, <_>::default()).await.unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].as_text().unwrap().contains("\"one\""));
    let deleted = call(tool(&provider, "delete"), both).await.unwrap();
    assert_eq!(deleted, json!({"processed_keys": ["one"]}));
    let left = collection.get(["one", "two"]).await.unwrap();
    assert_eq!(left, [Record::new("two", "secret")]);
}
