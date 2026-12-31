use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, GetOptions, InMemoryStore, Key, List, Order,
    Search, UpsertOptions,
};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{found, ids, with_database, write};
use crate::conftest::{Shape, record};

fn free() -> UpsertOptions {
    UpsertOptions::keep_vectors()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_lifecycle_crud_multiple_vectors_and_aliases() {
    with_database(|database| async move {
        let (store, options) = (database.store(), JsonMap::new());
        let name = "quoted\"; -- table";
        let shape = Shape {
            second_vector: true,
            ..Shape::default()
        };
        let documents = Collection::<Value>::open(&store, name, shape.definition()).unwrap();
        assert!(!documents.exists().await.unwrap());
        assert_eq!(
            store.list_collections(&options).await.unwrap(),
            Vec::<String>::new()
        );
        documents.ensure_exists().await.unwrap();
        documents.ensure_exists().await.unwrap();
        assert!(store.collection_exists(name, &options).await.unwrap());
        assert_eq!(store.list_collections(&options).await.unwrap(), [name]);
        assert_eq!(
            documents.list(List::new()).await.unwrap(),
            Vec::<Value>::new()
        );
        let first = Search::vector(vec![1.0_f32, 0.0, 0.0]).vector_field("embedding");
        assert_eq!(found(&documents, first).await, Vec::new());
        let records = [
            record("a", json!({"secondary": [0.0, 1.0, 0.0]})),
            record("b", json!({"secondary": null})),
        ];
        let keys = documents.upsert_with(&records, &free()).await.unwrap();
        assert_eq!(keys, ["a", "b"].map(Key::from));
        let vectors = GetOptions::new().include_vectors();
        let read = documents
            .get_with(["a", "missing", "a"], &vectors)
            .await
            .unwrap();
        assert_eq!(read, [records[0].clone(), records[0].clone()]);
        for row in documents.list(List::new()).await.unwrap() {
            assert!(row.get("embedding").is_none() && row.get("secondary").is_none());
        }
        let second = Search::vector(vec![0.0_f32, 1.0, 0.0]).vector_field("secondary");
        let results = found(&documents, second.include_vectors()).await;
        assert_eq!(ids(&results), ["a"]);
        assert_eq!(results[0].record["secondary"], json!([0.0, 1.0, 0.0]));
        documents.delete(["missing", "a"]).await.unwrap();
        let left = documents.list(List::new()).await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0]["id"], "b");
        store.delete_collection(name, &options).await.unwrap();
        store.delete_collection(name, &options).await.unwrap();
        assert!(!documents.exists().await.unwrap());
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_filters_match_portable_semantics_in_database() {
    with_database(|database| async move {
        let postgres = database.create(Shape::default().definition()).await;
        let store = InMemoryStore::new();
        let memory = Collection::<Value>::open(&store, None, Shape::default().definition()).unwrap();
        memory.ensure_exists().await.unwrap();
        let rows = [
            record("a", json!({"text": "100%_!\\ exact", "tags": [true, null, "tag", ["x", true]]})),
            record("b", json!({"text": "100xx!\\ exact", "number": 2, "flag": false, "tags": [1, "other", ["x", 1]]})),
            record("c", json!({"text": "", "number": 3, "tags": []})),
            record("d", json!({"text": null, "number": null, "flag": null, "tags": null, "embedding": null})),
        ];
        write(&postgres, &rows).await;
        write(&memory, &rows).await;
        let mixed = || [json!(true), json!(2), Value::Null];
        let none = Vec::<Value>::new;
        for filter in [
            Filter::eq("number", 1),
            Filter::eq("number", true),
            Filter::eq("flag", 1),
            Filter::eq("flag", true),
            Filter::ne("number", true),
            Filter::ne("flag", 1),
            Filter::ne("number", 1),
            Filter::gt("number", 1),
            Filter::gt("number", 1.5),
            Filter::gte("number", 2),
            Filter::lt("number", 2),
            Filter::lt("number", 1e300),
            Filter::lte("number", 2),
            Filter::between("number", 1, 2),
            Filter::between("number", 2, 1),
            Filter::is_in("number", mixed()),
            Filter::not_in("number", mixed()),
            Filter::is_in("number", none()),
            Filter::not_in("number", none()),
            Filter::exists("number"),
            Filter::is_null("number"),
            Filter::is_not_null("number"),
            Filter::contains("tags", true),
            Filter::contains("tags", 1),
            Filter::contains_any("tags", [Value::Null]),
            Filter::contains("tags", json!(["x", true])),
            Filter::contains_any("tags", [json!(true), json!("other")]),
            Filter::contains_all("tags", [json!(true), json!("tag")]),
            Filter::contains_any("tags", none()),
            Filter::contains_all("tags", none()),
            Filter::eq("tags", json!([])),
            Filter::contains_text("text", "%_"),
            Filter::starts_with("text", "100%"),
            Filter::ends_with("text", "!\\ exact"),
            Filter::contains_text("text", ""),
            Filter::contains_text("text", "'; DROP TABLE documents; --"),
            !Filter::gt("number", 2),
            !Filter::contains_text("text", "%_"),
            !Filter::not_in("number", [1]),
            Filter::lte("number", 2).and(Filter::eq("flag", true).or(Filter::contains("tags", "other"))),
        ] {
            let name = format!("{filter:?}");
            let list = || List::new().filter(filter.clone());
            let expected = memory.list(list()).await.unwrap();
            let expected: Vec<_> = expected.iter().map(|row| row["id"].as_str().unwrap()).collect();
            let actual = postgres.list(list()).await.unwrap();
            let actual: Vec<_> = actual.iter().map(|row| row["id"].as_str().unwrap()).collect();
            assert_eq!(actual, expected, "{name}");
            // The same filter in a search. The row d has no vector.
            let search = Search::vector(vec![1.0_f32, 0.0, 0.0]).filter(filter);
            let results = found(&postgres, search.top(10).score_threshold(0.1)).await;
            let with_vector: Vec<_> = expected.into_iter().filter(|id| *id != "d").collect();
            assert_eq!(ids(&results), with_vector, "{name}");
        }
        let page = List::new().order_by("number", Order::Descending).top(2).skip(1);
        let page = postgres.list(page).await.unwrap();
        assert_eq!([&page[0]["id"], &page[1]["id"]], ["b", "a"]);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_generated_and_preserved_typed_keys() {
    for (key, explicit) in [
        (FieldType::Integer, Key::Integer(1000)),
        (FieldType::Uuid, Key::Uuid(Uuid::from_u128(5))),
        (FieldType::Text, Key::from("chosen")),
    ] {
        with_database(|database| async move {
            let shape = Shape {
                key,
                generated: true,
                ..Shape::default()
            };
            let documents = database.create(shape.definition()).await;
            let mut omitted = record("", json!({}));
            omitted.as_object_mut().unwrap().remove("id");
            let records = [
                record(Value::Null, json!({})),
                record(explicit.to_json(), json!({})),
                omitted,
            ];
            let mut keys = documents.upsert_with(&records, &free()).await.unwrap();
            assert_eq!(keys[1], explicit);
            assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2]);
            keys.reverse();
            let read = documents.get(keys.clone()).await.unwrap();
            let ids: Vec<_> = read.iter().map(|row| row["id"].clone()).collect();
            assert_eq!(ids, keys.iter().map(Key::to_json).collect::<Vec<_>>());
            let again =
                ["updated", "last"].map(|text| record(explicit.to_json(), json!({"text": text})));
            write(&documents, &again).await;
            let read = documents.get([explicit]).await.unwrap();
            assert_eq!(read[0]["text"], "last");
            documents.delete(keys).await.unwrap();
            assert_eq!(
                documents.list(List::new()).await.unwrap(),
                Vec::<Value>::new()
            );
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_atomic_batch_failure_does_not_rollback_callers_prior_work() {
    with_database(|database| async move {
        let documents = database.create(Shape::default().definition()).await;
        write(&documents, &[record("prior", json!({}))]).await;
        // A rule that the store does not know refuses the second record.
        let table = format!("{}.documents", database.schema);
        let rule = format!("ALTER TABLE {table} ADD CHECK (number < 100)");
        database.admin.batch_execute(&rule).await.unwrap();
        let records = [
            record("new", json!({})),
            record("bad", json!({"number": 100})),
        ];
        let error = documents.upsert_with(&records, &free()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
        assert!(
            !format!("{error:?}").contains("literal"),
            "no value of a record in an error"
        );
        let wrong = [
            record("new", json!({})),
            record("bad", json!({"embedding": [1.0]})),
        ];
        let error = documents.upsert_with(&wrong, &free()).await.unwrap_err();
        assert!(error.to_string().contains("index 1"));
        let left = documents.list(List::new()).await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0]["id"], "prior");
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_missing_schema_is_not_created() {
    with_database(|database| async move {
        let absent = format!("{}_absent", database.schema);
        let store = agent_framework_postgres::PostgresStore::builder()
            .connection_string(database.address.as_str())
            .schema(absent.as_str());
        let store = store.build().unwrap();
        let definition = Shape::default().definition();
        let documents = Collection::<Value>::open(&store, None, definition).unwrap();
        let error = documents.ensure_exists().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
        let query = "SELECT 1 FROM pg_namespace WHERE nspname = $1";
        assert!(
            database
                .admin
                .query(query, &[&absent])
                .await
                .unwrap()
                .is_empty()
        );
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_msgspec_typed_roundtrip() {
    #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Native {
        id: Uuid,
        day: String,
        timestamp: String,
        data: String,
        details: Value,
        embedding: Option<Vec<f32>>,
    }
    with_database(|database| async move {
        let definition = Definition::new([
            Field::key("id", FieldType::Uuid),
            Field::data("day", FieldType::Date),
            Field::data("timestamp", FieldType::DateTime),
            Field::data("data", FieldType::Bytes),
            Field::data("details", FieldType::Json),
            Field::vector("embedding", 3),
        ]);
        let native = Collection::<Native>::open(&database.store(), "native", definition.unwrap());
        let native = native.unwrap();
        native.ensure_exists().await.unwrap();
        let row = Native {
            id: Uuid::new_v4(),
            day: "2026-09-08".to_owned(),
            timestamp: "2026-09-08T00:00:00Z".to_owned(),
            data: "AGJpbmFyeQ==".to_owned(),
            details: json!({"nested": [true, 1, null]}),
            embedding: Some(vec![1.0, 0.0, 0.0]),
        };
        let keys = native
            .upsert_with(std::slice::from_ref(&row), &free())
            .await
            .unwrap();
        assert_eq!(keys, [Key::Uuid(row.id)]);
        let vectors = GetOptions::new().include_vectors();
        let read = native.get_with([row.id], &vectors).await.unwrap();
        assert_eq!(read, std::slice::from_ref(&row));
        assert_eq!(native.get([row.id]).await.unwrap()[0].embedding, None);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_identity_collision_fails_instead_of_overwriting() {
    with_database(|database| async move {
        let shape = Shape {
            key: FieldType::Integer,
            generated: true,
            ..Shape::default()
        };
        let documents = database.create(shape.definition()).await;
        write(&documents, &[record(1, json!({"text": "preserve"}))]).await;
        let new = [record(Value::Null, json!({"text": "must not overwrite"}))];
        let error = documents.upsert_with(&new, &free()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
        assert_eq!(documents.get([1_i64]).await.unwrap()[0]["text"], "preserve");
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in POSTGRES_TEST_CONNECTION_STRING"]
async fn test_generated_key_only_table_and_zero_vectors() {
    with_database(|database| async move {
        let only = Definition::new([Field::key("id", FieldType::Uuid).auto_generated()]).unwrap();
        let only = database.create(only.named("keys")).await;
        let keys = only
            .upsert_with(&[json!({}), json!({})], &free())
            .await
            .unwrap();
        assert_ne!(keys[0], keys[1]);
        let known = json!({"id": keys[0].to_json()});
        let again = only
            .upsert_with(std::slice::from_ref(&known), &free())
            .await
            .unwrap();
        assert_eq!(again, keys[..1]);
        assert_eq!(only.get([keys[0].clone()]).await.unwrap(), [known]);
        let documents = database.create(Shape::default().definition()).await;
        let zero = record("zero", json!({"embedding": [0.0, 0.0, 0.0]}));
        write(&documents, &[zero, record("nonzero", json!({}))]).await;
        // A vector of zeros has no direction, so the cosine distance to it is no number.
        assert_eq!(
            found(&documents, Search::vector(vec![0.0_f32; 3])).await,
            Vec::new()
        );
        let results = found(&documents, Search::vector(vec![1.0_f32, 0.0, 0.0])).await;
        assert_eq!(ids(&results), ["nonzero"]);
    })
    .await;
}
