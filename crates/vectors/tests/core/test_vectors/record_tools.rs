//! Tools for records by key.

use agent_framework_core::{Tool, ToolContext};
use agent_framework_types::{Content, ErrorKind, JsonMap};
use agent_framework_vectors::embedding::EmbeddingOptions;
use agent_framework_vectors::tools::{DeleteTool, GetTool, UpsertTool};
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, InMemoryStore, UpsertOptions,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::{FakeEmbedder, FakeStore, Record, assert_error, call, call_error, object};

fn keep(collection: &Collection<Record>) -> UpsertTool<Record> {
    UpsertTool::new(collection).options(UpsertOptions::keep_vectors())
}

fn record_schema(tool: &Tool) -> Value {
    tool.spec().parameters["properties"]["records"]["items"].clone()
}

#[tokio::test]
async fn test_vector_crud_tools_round_trip_records() {
    let collection = FakeStore::new().records();
    let upsert = keep(&collection).optional(["vector"]).build().unwrap();
    let get = GetTool::new(&collection).build().unwrap();
    let delete = DeleteTool::new(&collection).build().unwrap();
    assert!(upsert.spec().needs_approval);
    assert!(!get.spec().needs_approval);
    assert!(delete.spec().needs_approval);
    let schema = record_schema(&upsert);
    assert_eq!(schema["required"], json!(["id", "text"]));
    assert_eq!(schema["properties"].as_object().unwrap().len(), 3);
    assert_eq!(
        upsert.spec().parameters["properties"]["records"]["maxItems"],
        100
    );

    let record = json!({"id": "one", "text": "first", "vector": [1.0, 0.0]});
    let written = call(&upsert, json!({"records": [record]})).await.unwrap();
    assert_eq!(written, json!({"keys": ["one"]}));
    let keys = json!({"keys": ["one"]});
    let read = call(&get, keys.clone()).await.unwrap();
    assert_eq!(read, json!({"records": [{"id": "one", "text": "first"}]}));

    let mapped = GetTool::new(&collection).map(|record| format!("{}: {}", record.id, record.text));
    let arguments = object(keys.clone());
    let contents = mapped
        .build()
        .unwrap()
        .invoke(arguments, ToolContext::default())
        .await
        .unwrap();
    assert_eq!(contents, [Content::text("one: first")]);

    let deleted = call(&delete, keys.clone()).await.unwrap();
    assert_eq!(deleted, json!({"processed_keys": ["one"]}));
    assert_eq!(call(&get, keys).await.unwrap(), json!({"records": []}));
}

#[tokio::test]
async fn test_upsert_tool_forwards_provider_embedding_options() {
    let embedder = FakeEmbedder::new();
    let store = FakeStore::new();
    let collection = store.records().with_embedder(embedder.clone());
    let task = EmbeddingOptions::new().with("task_type", "RETRIEVAL_DOCUMENT");
    let choices = [
        (
            UpsertOptions::new().embedding(task.clone()),
            "document",
            8.0_f32,
        ),
        (
            UpsertOptions::new().embedding_of("vector", task.clone()),
            "more text",
            9.0,
        ),
    ];
    for (options, source, length) in choices {
        let tool = UpsertTool::new(&collection)
            .options(options)
            .build()
            .unwrap();
        let record = json!({"id": "one", "text": "body", "vector": source});
        call(&tool, json!({"records": [record]})).await.unwrap();
        assert_eq!(embedder.options(), task.clone().dimensions(2));
        assert_eq!(store.stored("one").vectors["vector"], [length, 0.5].into());
    }
}

fn auto_keys(ty: FieldType) -> Collection<JsonMap> {
    let fields = [
        Field::key("id", ty).auto_generated(),
        Field::data("text", FieldType::Text),
    ];
    let definition = Definition::new(fields).unwrap();
    Collection::open(&InMemoryStore::new(), "auto_keys", definition).unwrap()
}

#[tokio::test]
async fn test_vector_crud_tools_support_auto_generated_keys_when_model_can_omit_them() {
    let collection = auto_keys(FieldType::Text);
    collection.ensure_exists().await.unwrap();
    let tool = UpsertTool::new(&collection).build().unwrap();
    let schema = record_schema(&tool);
    assert_eq!(schema["properties"]["id"], json!({"type": "string"}));
    assert_eq!(schema["required"], json!(["text"]));
    let written = call(&tool, json!({"records": [{"text": "generated"}]}))
        .await
        .unwrap();
    let [Value::String(key)] = &written["keys"].as_array().unwrap()[..] else {
        panic!("there is one key");
    };
    assert_eq!(collection.get([key]).await.unwrap()[0]["text"], "generated");
}

/// The record type of the program can have an optional key: then a record without one is fine.
#[tokio::test]
async fn test_vector_upsert_tool_omits_auto_key_when_typed_model_has_default() {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct DefaultAutoKey {
        text: String,
        id: Option<String>,
    }
    let fields = [
        Field::data("text", FieldType::Text),
        Field::key("id", FieldType::Text).auto_generated(),
    ];
    let definition = Definition::new(fields).unwrap();
    let collection: Collection<DefaultAutoKey> =
        Collection::open(&InMemoryStore::new(), "default_auto_key", definition).unwrap();
    collection.ensure_exists().await.unwrap();
    let tool = UpsertTool::new(&collection).build().unwrap();
    assert_eq!(record_schema(&tool)["required"], json!(["text"]));
    let written = call(&tool, json!({"records": [{"text": "generated"}]}))
        .await
        .unwrap();
    assert_eq!(written["keys"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn test_vector_crud_tools_round_trip_uuid_keys_as_json_strings() {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct UuidRecord {
        id: Uuid,
        text: String,
    }
    let fields = [
        Field::key("id", FieldType::Uuid),
        Field::data("text", FieldType::Text),
    ];
    let definition = Definition::new(fields).unwrap();
    let collection: Collection<UuidRecord> =
        Collection::open(&InMemoryStore::new(), "uuid_records", definition).unwrap();
    collection.ensure_exists().await.unwrap();
    let id = Uuid::new_v4().to_string();
    let upsert = UpsertTool::new(&collection).build().unwrap();
    let get = GetTool::new(&collection).build().unwrap();
    let schema = &record_schema(&upsert)["properties"]["id"];
    assert_eq!(*schema, json!({"type": "string", "format": "uuid"}));
    let record = json!({"id": id, "text": "uuid"});
    let written = call(&upsert, json!({"records": [record]})).await.unwrap();
    assert_eq!(written, json!({"keys": [id]}));
    // A model can write the same UUID in big letters.
    let read = call(&get, json!({"keys": [id.to_uppercase()]}))
        .await
        .unwrap();
    assert_eq!(read, json!({"records": [record]}));
}

#[test]
fn test_vector_crud_tools_reject_unknown_native_key_schema() {
    let fields = [
        Field::key("id", FieldType::Other("native".to_owned())),
        Field::data("text", FieldType::Text),
    ];
    let collection = FakeStore::of(Definition::new(fields).unwrap()).open::<JsonMap>();
    let (kind, message) = (ErrorKind::Unsupported, "no portable JSON schema");
    assert_error(GetTool::new(&collection).build(), kind, message);
    assert_error(DeleteTool::new(&collection).build(), kind, message);
    assert_error(UpsertTool::new(&collection).build(), kind, message);
}

#[tokio::test]
async fn test_vector_crud_tools_reject_empty_batches() {
    let collection = FakeStore::new().records();
    let tools = [
        (UpsertTool::new(&collection).build(), "records"),
        (GetTool::new(&collection).build(), "keys"),
        (DeleteTool::new(&collection).build(), "keys"),
    ];
    for (tool, name) in tools {
        let (path, text) = call_error(&tool.unwrap(), json!({name: []})).await;
        assert_eq!(path, name);
        assert!(text.contains("must not be empty"), "{text}");
    }
}

#[tokio::test]
async fn test_vector_crud_tools_enforce_configured_batch_limits() {
    let collection = FakeStore::new().records();
    let tools = [
        (
            keep(&collection).max_items(1).build(),
            "records",
            json!([{}, {}]),
        ),
        (
            GetTool::new(&collection).max_items(1).build(),
            "keys",
            json!(["one", "two"]),
        ),
        (
            DeleteTool::new(&collection).max_items(1).build(),
            "keys",
            json!(["one", "two"]),
        ),
    ];
    for (tool, name, items) in tools {
        let tool = tool.unwrap();
        assert_eq!(tool.spec().parameters["properties"][name]["maxItems"], 1);
        let (_, text) = call_error(&tool, json!({name: items})).await;
        assert!(text.contains("more than 1"), "{text}");
    }
    let built = GetTool::new(&collection).max_items(0).build();
    assert_error(built, ErrorKind::InvalidValue, "greater than zero");
}
