//! Makes the indexes.

use agent_framework_types::{ErrorKind, JsonMap, Result};
use agent_framework_vectors::{IndexKind, Metric};
use mongodb::bson::{Document, doc};
use serde_json::json;

use crate::fixtures::{Fields, Table, definition, last, map, opened};
use crate::support::tables::{Table as Documents, Tables};
use crate::support::{Fake, Trouble};

fn models(fake: &Fake) -> Vec<Document> {
    let commands = fake.commands("createIndexes");
    let models = commands.iter().map(|command| {
        let models = command.get_array("indexes").unwrap();
        models[0].as_document().unwrap().clone()
    });
    models.collect()
}

/// The indexes that the store makes for a definition.
async fn made(fields: Fields) -> Vec<Document> {
    let (fake, table) = opened(fields.build().unwrap()).await;
    table.ensure_exists().await.unwrap();
    models(&fake)
}

fn put(tables: &mut Tables, indexes: Vec<Document>) {
    let known = Documents {
        indexes,
        ..Documents::default()
    };
    tables.all.insert("documents".to_owned(), known);
}

async fn with(fields: Fields, indexes: Vec<Document>) -> (Fake, Table) {
    let (fake, table) = opened(fields.build().unwrap()).await;
    fake.change(|tables| put(tables, indexes));
    (fake, table)
}

async fn ensure(table: &Table) -> Result<()> {
    table.ensure_exists().await
}

/// Python makes the same names: `sha256("documents\0contentVector\0vector")`.
#[tokio::test]
async fn test_index_specs_use_documentdb_commands() {
    let fields = Fields {
        index: IndexKind::Hnsw,
        metric: Metric::DotProduct,
        options: json!({ "m": 12, "ef_construction": 48 }),
        ..Fields::default()
    };
    let models = made(fields).await;
    let vector = doc! {
        "name": "af_vector_91885e2520980c423d5e9f42c3cefa94",
        "key": { "contentVector": "cosmosSearch" },
        "cosmosSearchOptions": {
            "kind": "vector-hnsw",
            "dimensions": 3_i64,
            "similarity": "IP",
            "m": 12_i64,
            "efConstruction": 48_i64,
        },
    };
    assert_eq!(models[0], vector);
    let category =
        doc! { "name": "af_filter_d3023344b19169d16ab79ef9151dd70a", "key": { "category": 1 } };
    assert_eq!(models[1], category);
}

#[tokio::test]
async fn test_index_compatibility_canonicalizes_documented_defaults() {
    let index = |more: Document| {
        let mut options = doc! { "kind": "vector-hnsw", "dimensions": 3.0, "similarity": "cos" };
        options.extend(more);
        doc! {
            "name": "administrator_name",
            "key": { "contentVector": "cosmosSearch" },
            "cosmosSearch": options,
        }
    };
    let (fake, table) = with(Fields::index(IndexKind::Hnsw), vec![index(doc! {})]).await;
    ensure(&table).await.unwrap();
    // Only the indexes for filters are new.
    let models = models(&fake);
    assert!(
        models
            .iter()
            .all(|it| !it.contains_key("cosmosSearchOptions"))
    );

    for (more, text) in [
        (doc! { "m": 32 }, "incompatible"),
        (doc! { "other": 1 }, "unsupported option"),
    ] {
        let (_fake, table) = with(Fields::index(IndexKind::Hnsw), vec![index(more)]).await;
        let error = ensure(&table).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.to_string().contains(text), "{error}");
    }
}

#[tokio::test]
async fn test_filter_index_compatibility_rejects_semantic_options() {
    let index = |more: Document| {
        let mut index = doc! { "name": "existing", "key": { "category": 1 } };
        index.extend(more);
        index
    };
    let (fake, table) = with(Fields::default(), vec![index(doc! {})]).await;
    ensure(&table).await.unwrap();
    let models = models(&fake);
    let key = doc! { "category": 1 };
    assert!(
        models
            .iter()
            .all(|it| it.get_document("key").unwrap() != &key)
    );

    for option in [
        doc! { "unique": true },
        doc! { "sparse": true },
        doc! { "partialFilterExpression": { "category": { "$exists": true } } },
        doc! { "expireAfterSeconds": 60 },
        doc! { "collation": { "locale": "en" } },
    ] {
        let (_fake, table) = with(Fields::default(), vec![index(option.clone())]).await;
        let error = ensure(&table).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{option}");
        let text = error.to_string();
        assert!(text.contains("incompatible options"), "{text}");
    }
}

#[tokio::test]
async fn test_ensure_index_command_and_narrow_race_revalidation() {
    let models = made(Fields::default()).await;
    let (fake, table) = opened(definition()).await;
    let vector = models[0].clone();
    let other = vector.clone();
    let race = |tables: &mut Tables| put(tables, vec![other]);
    fake.trouble("createIndexes", Trouble::Before(Box::new(race)));
    fake.trouble("createIndexes", Trouble::Refuse(85, "IndexOptionsConflict"));
    let options = map(json!({ "max_time_ms": 5000 }));
    // The first index is there two times now. The second one is refused, and nobody made it.
    let error = table.raw().ensure_exists(&options).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    let first = fake.commands("createIndexes").remove(0);
    assert_eq!(first.get_i64("maxTimeMS").unwrap(), 5000);
    let sent = first.get_array("indexes").unwrap();
    assert_eq!(sent[0].as_document().unwrap(), &vector);

    // Another program made it, and the service refuses ours.
    let (fake, table) = with(Fields::default(), models[1..].to_vec()).await;
    let all = models.clone();
    let race = |tables: &mut Tables| put(tables, all);
    fake.trouble("createIndexes", Trouble::Before(Box::new(race)));
    table.raw().ensure_exists(&options).await.unwrap();
    assert_eq!(fake.commands("createIndexes").len(), 1);
}

#[tokio::test]
async fn test_unrelated_index_failure_is_not_suppressed() {
    let (fake, table) = opened(definition()).await;
    fake.trouble("createIndexes", Trouble::Refuse(13, "Unauthorized"));
    let error = ensure(&table).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidAuth);
}

#[tokio::test]
async fn test_ensure_collection_reconciles_each_vector_and_filter_index() {
    let fields = Fields {
        second_vector: true,
        ..Fields::default()
    };
    let (fake, table) = opened(fields.build().unwrap()).await;
    ensure(&table).await.unwrap();
    let models = models(&fake);
    let keys: Vec<_> = models
        .iter()
        .map(|model| model.get_document("key").unwrap().clone())
        .collect();
    assert_eq!(keys[0], doc! { "contentVector": "cosmosSearch" });
    assert_eq!(keys[1], doc! { "titleVector": "cosmosSearch" });
    assert!(keys.contains(&doc! { "category": 1 }));
    assert_eq!(keys.len(), 7);
    // Nothing to do the second time, and nothing at all without indexes.
    fake.forget();
    ensure(&table).await.unwrap();
    assert_eq!(fake.commands("createIndexes").len(), 0);
    fake.forget();
    let options: JsonMap = map(json!({ "create_indexes": false }));
    table.raw().ensure_exists(&options).await.unwrap();
    assert_eq!(fake.names(), ["listCollections"]);
}

#[tokio::test]
async fn test_incompatible_existing_index_is_not_replaced() {
    let mut index = made(Fields::default()).await.remove(0);
    let options = index.get_document_mut("cosmosSearchOptions").unwrap();
    options.insert("dimensions", 4);
    index.insert("name", "existing");
    let (fake, table) = with(Fields::default(), vec![index]).await;
    let error = ensure(&table).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("incompatible"), "{error}");
    assert_eq!(fake.commands("createIndexes").len(), 0);
    assert_eq!(
        last(&fake, "listIndexes").get_str("$db").unwrap(),
        "vectors"
    );
}
