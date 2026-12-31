use std::sync::Arc;

use agent_framework_duckdb::DuckDbStore;
use agent_framework_sql::testing::FakeDatabase;
use agent_framework_types::ErrorKind::{InvalidType, InvalidValue, Unsupported};
use agent_framework_types::Result;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, IndexKind, List, Metric, Order,
};
use serde_json::{Value, json};

use crate::conftest::{definition, documents, object, small};

#[tokio::test]
async fn test_unsupported_filters_fail_loudly() {
    let database = FakeDatabase::default();
    let documents = documents(&database);
    for (filter, kind) in [
        (Filter::eq("tags", json!(["example"])), Unsupported),
        (Filter::contains("tags", "example"), Unsupported),
        (Filter::eq("tags.nested", "example"), Unsupported),
        (Filter::is_null("embedding"), Unsupported),
        (Filter::new("text", "duckdb.raw", "anything"), Unsupported),
        (Filter::starts_with("priority", "1"), InvalidType),
        (Filter::gt("active", 1), Unsupported),
        (Filter::gt("priority", true), InvalidType),
    ] {
        let name = format!("{filter:?}");
        let error = documents.list(List::new().filter(filter)).await;
        assert_eq!(error.unwrap_err().kind(), kind, "{name}");
    }
    assert_eq!(database.events(), Vec::new());
}

#[tokio::test]
async fn test_invalid_order_and_operation_options_fail_loudly() {
    let database = FakeDatabase::default();
    let documents = documents(&database);
    for name in ["tags", "embedding", "text.nested"] {
        let list = List::new().order_by(name, Order::Ascending);
        let error = documents.list(list).await.unwrap_err();
        assert!(matches!(error.kind(), Unsupported | InvalidValue), "{name}");
    }
    let list = List::new().order_by("missing", Order::Ascending);
    let error = documents.list(list).await.unwrap_err();
    assert!(error.to_string().contains("missing"), "{error}");
    let list = List::new().provider_option("timeout", 4);
    let error = documents.list(list).await.unwrap_err();
    assert!(error.to_string().contains("timeout"), "{error}");
    let options = object(json!({"index": true}));
    let error = documents.raw().ensure_exists(&options).await.unwrap_err();
    assert!(error.to_string().contains("index"), "{error}");
    assert_eq!(database.events(), Vec::new());
}

fn try_open(name: &str, definition: Definition) -> Result<Collection<Value>> {
    let database = Arc::new(FakeDatabase::default());
    let store = DuckDbStore::builder().database(database).build().unwrap();
    Collection::open(&store, name, definition)
}

#[test]
fn test_model_options_rejected_before_connecting() {
    let model = |key: Field, text: Field, vector: Field| {
        let definition = Definition::new([key, text, vector])?;
        try_open("rows", definition).map(drop)
    };
    let key = || Field::key("id", FieldType::Text);
    let text = || Field::data("text", FieldType::Text);
    let vector = || Field::vector("embedding", 3);
    model(key(), text(), vector()).unwrap();
    for wrong in [
        model(Field::key("id", FieldType::Float), text(), vector()),
        model(
            Field::key("id", FieldType::Integer).auto_generated(),
            text(),
            vector(),
        ),
        model(key(), text().indexed(), vector()),
        model(key(), text().full_text_indexed(), vector()),
        model(key(), text(), vector().index(IndexKind::Hnsw)),
        model(key(), text(), vector().metric(Metric::Hamming)),
    ] {
        let kind = wrong.unwrap_err().kind();
        assert!(matches!(kind, Unsupported | InvalidValue), "{kind:?}");
    }
    let twice = small("rows", [text().stored_as("ID")]);
    let error = try_open("rows", twice).err().unwrap();
    assert!(error.to_string().contains("ignoring case"), "{error}");
    let error = try_open("unsafe\0name", definition()).err().unwrap();
    assert!(error.to_string().contains("NUL"), "{error}");
}
