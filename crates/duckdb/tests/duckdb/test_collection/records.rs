use agent_framework_types::ErrorKind;
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, Filter, GetOptions, Key, List, Metric,
    Order, Search,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::conftest::{Folder, create, definition, execute, ids, record, small, write};

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_batch_crud_preserves_key_order_and_upserts() {
    let folder = Folder::new();
    let store = folder.store("vectors.duckdb");
    let documents = create(&store, definition()).await;
    let second = json!({"text": "second text", "priority": 2, "embedding": [0.0, 1.0, 0.0]});
    let records = [record("first", json!({})), record("second", second)];
    let keys = write(&documents, &records).await.unwrap();
    assert_eq!(keys, ["first", "second"].map(Key::from));
    let again = [record("first", json!({"priority": 3}))];
    write(&documents, &again).await.unwrap();
    let vectors = GetOptions::new().include_vectors();
    let wanted = ["second", "missing", "first", "second"];
    let read = documents.get_with(wanted, &vectors).await.unwrap();
    assert_eq!(ids(&read), ["second", "first", "second"]);
    assert_eq!(read[1]["priority"], 3);
    assert_eq!(read[0]["embedding"], json!([0.0, 1.0, 0.0]));
    assert_eq!(read[1]["tags"], json!(["example", true]));
    let list = List::new().order_by("priority", Order::Descending);
    assert_eq!(
        ids(&documents.list(list).await.unwrap()),
        ["first", "second"]
    );
    documents
        .delete(["missing", "first", "second"])
        .await
        .unwrap();
    let none = Vec::<Value>::new();
    assert_eq!(documents.get(["first", "second"]).await.unwrap(), none);
    assert_eq!(write(&documents, &[]).await.unwrap(), Vec::new());
    assert_eq!(documents.get(Vec::<Key>::new()).await.unwrap(), none);
    documents.delete(Vec::<Key>::new()).await.unwrap();
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Article {
    id: String,
    text: String,
    embedding: Option<Vec<f32>>,
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_typed_model_roundtrips_and_searches() {
    let folder = Folder::new();
    let store = folder.store("typed.duckdb");
    let definition = Definition::new([
        Field::key("id", FieldType::Text).stored_as("article_id"),
        Field::data("text", FieldType::Text),
        Field::vector("embedding", 3),
    ]);
    let articles = Collection::<Article>::open(&store, "articles", definition.unwrap()).unwrap();
    articles.ensure_exists().await.unwrap();
    let full = Article {
        id: "one".to_owned(),
        text: "typed".to_owned(),
        embedding: Some(vec![1.0, 0.0, 0.0]),
    };
    let plain = Article {
        embedding: None,
        ..full.clone()
    };
    let options = agent_framework_vectors::UpsertOptions::keep_vectors();
    let keys = articles.upsert_with(std::slice::from_ref(&full), &options);
    assert_eq!(keys.await.unwrap(), [Key::from("one")]);
    assert_eq!(
        articles.get(["one"]).await.unwrap(),
        std::slice::from_ref(&plain)
    );
    let vectors = GetOptions::new().include_vectors();
    assert_eq!(articles.get_with(["one"], &vectors).await.unwrap(), [full]);
    let results = articles.search(Search::vector(vec![1.0_f32, 0.0, 0.0]));
    let results = results.await.unwrap().collect().await.unwrap();
    assert_eq!(results[0].record, plain);
    assert!(results[0].score.unwrap().abs() < 1e-6);
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_typed_uuid_date_datetime_bytes_json_and_float32_vectors() {
    let folder = Folder::new();
    // The zone of the computer must not change a time.
    let builder = folder
        .builder("types.duckdb")
        .config("TimeZone", "Asia/Tokyo");
    let definition = Definition::new([
        Field::key("id", FieldType::Uuid),
        Field::data("created", FieldType::DateTime),
        Field::data("event_date", FieldType::Date),
        Field::data("attachment", FieldType::Bytes),
        Field::data("payload", FieldType::Json),
        Field::data("reading", FieldType::Float),
        Field::vector("embedding", 3)
            .element(Element::Float32)
            .metric(Metric::EuclideanDistance),
    ]);
    let store = builder.build().unwrap();
    let values = create(&store, definition.unwrap().named("typed_values")).await;
    let id = Uuid::parse_str("a16b0f43-39b2-4c5a-a0fa-9a7f266685c6").unwrap();
    let original = json!({
        "id": id,
        "created": "2026-09-23T09:30:00.000001Z",
        "event_date": "2026-09-23",
        "attachment": "AP8=",
        "payload": {"labels": [true, 3, "mixed"]},
        "reading": 1.25,
        "embedding": [0.1_f32, 0.2_f32, 0.3_f32],
    });
    let keys = write(&values, std::slice::from_ref(&original)).await;
    assert_eq!(keys.unwrap(), [Key::Uuid(id)]);
    let vectors = GetOptions::new().include_vectors();
    let read = values.get_with([id], &vectors).await.unwrap();
    assert_eq!(read, [original]);
    for filter in [
        Filter::eq("event_date", "2026-09-23"),
        Filter::gte("created", "2026-09-23T11:30:00.000001+02:00"),
        Filter::eq("created", "2026-09-23T09:30:00.000001Z"),
        Filter::eq("id", id.to_string()),
        Filter::eq("attachment", "AP8="),
    ] {
        let name = format!("{filter:?}");
        let rows = values.list(List::new().filter(filter)).await.unwrap();
        assert_eq!(rows.len(), 1, "{name}");
    }
    let results = values.search(Search::vector(vec![0.0_f32; 3])).await;
    assert_eq!(results.unwrap().collect().await.unwrap().len(), 1);
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_generated_string_and_uuid_keys() {
    for ty in [FieldType::Text, FieldType::Uuid] {
        let folder = Folder::new();
        let definition = Definition::new([
            Field::key("id", ty.clone()).auto_generated(),
            Field::data("text", FieldType::Text),
        ]);
        let store = folder.store("generated.duckdb");
        let rows = create(&store, definition.unwrap().named("generated")).await;
        let records = [
            json!({"text": "first"}),
            json!({"id": null, "text": "second"}),
        ];
        let keys = rows.upsert(&records).await.unwrap();
        assert_ne!(keys[0], keys[1]);
        for key in &keys {
            assert_eq!(matches!(key, Key::Uuid(_)), ty == FieldType::Uuid);
        }
        let read = rows.get(keys).await.unwrap();
        assert_eq!([&read[0]["text"], &read[1]["text"]], ["first", "second"]);
    }
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_scalar_filters_and_ordering() {
    let folder = Folder::new();
    let store = folder.store("vectors.duckdb");
    let documents = create(&store, definition()).await;
    let b = json!({"text": "alpha", "priority": 1, "active": false, "embedding": [0.0, 1.0, 0.0]});
    let records = [
        record("a", json!({"text": "alpha%_!", "priority": 3})),
        record("b", b),
        record(
            "c",
            json!({"text": null, "priority": null, "embedding": null}),
        ),
    ];
    write(&documents, &records).await.unwrap();
    let by_priority = || List::new().order_by("priority", Order::Descending);
    let one = || [Value::Null, json!(1)];
    let none = Vec::<Value>::new;
    for (filter, expected) in [
        (Filter::contains_text("text", "%_!"), &["a"][..]),
        (Filter::starts_with("text", "alpha"), &["a", "b"]),
        (Filter::ends_with("text", "alpha"), &["b"]),
        (Filter::is_null("text"), &["c"]),
        (Filter::is_not_null("text"), &["a", "b"]),
        (Filter::exists("text"), &["a", "b", "c"]),
        (Filter::gte("priority", 2), &["a"]),
        (Filter::between("priority", 1, 3), &["a", "b"]),
        (Filter::is_in("priority", one()), &["b"]),
        (Filter::not_in("priority", one()), &["a"]),
        (Filter::is_in("priority", none()), &[]),
        (Filter::not_in("priority", none()), &["a", "b"]),
        (Filter::eq("active", 1), &[]),
        (Filter::ne("active", 1), &["a", "b", "c"]),
        (
            Filter::starts_with("text", "alpha").and(!Filter::eq("active", false)),
            &["a"],
        ),
        (!Filter::gt("priority", 2), &["b", "c"]),
    ] {
        let name = format!("{filter:?}");
        let list = by_priority().filter(filter).top(10);
        let rows = documents.list(list).await.unwrap();
        assert_eq!(ids(&rows), expected, "{name}");
    }
    let page = documents.list(by_priority().top(1).skip(1)).await.unwrap();
    assert_eq!(ids(&page), ["b"]);
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_all_identifiers_and_values_are_safe() {
    let folder = Folder::new();
    let store = folder.store("safe.duckdb");
    let name = "unsafe\"; DROP TABLE safe; --";
    let text = Field::data("text", FieldType::Text).stored_as("body \"; DROP TABLE safe; --");
    let safe = create(&store, small("safe", [])).await;
    let hostile = create(&store, small(name, [text])).await;
    let payload = "' OR 1=1; DROP TABLE safe; --%_!";
    let row = json!({"id": "x", "text": payload});
    hostile.upsert(&[row]).await.unwrap();
    for filter in [
        Filter::eq("text", payload),
        Filter::contains_text("text", "%_!"),
    ] {
        let rows = hostile.list(List::new().filter(filter)).await.unwrap();
        assert_eq!(ids(&rows), ["x"]);
    }
    assert!(safe.exists().await.unwrap());
    assert!(hostile.exists().await.unwrap());
    hostile.ensure_deleted().await.unwrap();
    assert!(!hostile.exists().await.unwrap());
    assert!(safe.exists().await.unwrap());
}

#[tokio::test]
#[cfg_attr(
    not(feature = "driver"),
    ignore = "needs the feature `driver` and the library of DuckDB"
)]
async fn test_owned_upsert_rolls_back_on_driver_failure() {
    let folder = Folder::new();
    let table =
        "CREATE TABLE checked (id VARCHAR PRIMARY KEY, text VARCHAR CHECK (text <> 'fail'))";
    execute(&folder.path("transactions.duckdb"), table);
    let store = folder.store("transactions.duckdb");
    let rows = create(
        &store,
        small("checked", [Field::data("text", FieldType::Text)]),
    )
    .await;
    let row = |id: &str, text: &str| json!({"id": id, "text": text});
    let error = rows
        .upsert(&[row("one", "ok"), row("two", "fail")])
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.to_string().contains("DuckDB operation failed"));
    let source = std::error::Error::source(&error).unwrap().to_string();
    assert!(source.contains("Constraint Error"), "{source}");
    let read = rows.get(["one", "two"]).await.unwrap();
    assert_eq!(read, Vec::<Value>::new());
    // The connection is free for the next transaction.
    rows.upsert(&[row("one", "ok")]).await.unwrap();
    assert_eq!(rows.get(["one"]).await.unwrap().len(), 1);
}
