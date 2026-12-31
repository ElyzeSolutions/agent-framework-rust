//! Definitions and tables.

use agent_framework_oracle::OracleStore;
use agent_framework_sql::testing::FakeDatabase;
use agent_framework_types::{ErrorKind, JsonMap, Result};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, IndexKind, Metric,
};
use serde_json::Value;

use crate::conftest::{Fields, documents, embedding, key, store, text};

/// A store that would connect. The closure fails the test when it does.
fn try_open(definition: Definition) -> Result<Collection<Value>> {
    let store = OracleStore::builder().opener(|_| panic!("the store connects"));
    let store = store.dsn("unused").user("user").password("pass").build()?;
    Collection::open(&store, "AF_TABLE", definition)
}

#[test]
fn test_unsupported_model_capabilities_rejected_before_io() {
    let vector = |embedding: Field| Fields {
        embedding,
        ..Fields::default()
    };
    try_open(vector(embedding(65_535)).definition()).unwrap();
    for fields in [
        Fields {
            key: key(FieldType::Integer).auto_generated(),
            ..Fields::default()
        },
        vector(embedding(3).element(Element::Float16)),
        vector(embedding(3).element(Element::Uint8)),
        vector(embedding(3).index(IndexKind::Hnsw)),
        vector(embedding(3).metric(Metric::Hamming)),
        vector(embedding(65_536)),
        Fields {
            text: text(FieldType::Json),
            ..Fields::default()
        },
    ] {
        let definition = fields.definition();
        let name = format!("{definition:?}");
        let kind = try_open(definition).err().unwrap().kind();
        let refused = matches!(kind, ErrorKind::Unsupported | ErrorKind::InvalidValue);
        assert!(refused, "{name}");
    }
}

#[test]
fn test_missing_vector_and_data_index_rejected_before_connecting() {
    let id = || Field::key("id", FieldType::Text);
    let error = try_open(Definition::new([id()]).unwrap()).err().unwrap();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("vector"), "{error}");
    let fields = [
        id(),
        Field::data("text", FieldType::Text).indexed(),
        Field::vector("vector", 3),
    ];
    let error = try_open(Definition::new(fields).unwrap()).err().unwrap();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.to_string().contains("indexes"), "{error}");
}

#[tokio::test]
async fn test_lifecycle_sql_is_scoped_and_identifiers_are_quoted() {
    let database = FakeDatabase::with_rows(vec![vec![1.into()]]);
    let documents = documents(&database);
    documents.ensure_exists().await.unwrap();
    let create = &database.statements()[0].text;
    assert!(create.starts_with("CREATE TABLE IF NOT EXISTS \"AF_DOCUMENTS\" ("));
    assert!(create.contains("\"doc\"\"id\" VARCHAR2(512 BYTE) PRIMARY KEY"));
    assert!(create.contains("\"dense vector\" VECTOR(3, FLOAT32)"));
    assert!(documents.exists().await.unwrap());
    documents.ensure_deleted().await.unwrap();
    let expected = "DROP TABLE IF EXISTS \"AF_DOCUMENTS\" PURGE";
    assert_eq!(database.last().text, expected);
    for statement in database.statements() {
        assert!(!statement.text.contains("ALTER") && !statement.text.contains("SCHEMA"));
    }
}

#[tokio::test]
async fn test_hostile_table_name_is_quoted_and_bound_in_metadata_lookup() {
    let name = "x\"; DROP TABLE USERS; --";
    let database = FakeDatabase::with_rows(vec![vec![1.into()]]);
    let definition = Fields::default().definition();
    let items = Collection::<Value>::open(&store(&database), name, definition).unwrap();
    items.ensure_exists().await.unwrap();
    let statements = database.statements();
    let [create, find] = &statements[..] else {
        panic!("{statements:?}");
    };
    let start = "CREATE TABLE IF NOT EXISTS \"x\"\"; DROP TABLE USERS; --\" (";
    assert!(create.text.starts_with(start), "{}", create.text);
    assert_eq!(find.text, "SELECT 1 FROM USER_TABLES WHERE TABLE_NAME = :1");
    assert_eq!(find.values, [name]);
}

/// The server itself lets the second one of two callers go on. The store only looks what has the name then.
#[tokio::test]
async fn test_concurrent_create_checks_the_conflicting_object_is_a_table() {
    let table = FakeDatabase::with_rows(vec![vec![1.into()]]);
    documents(&table).ensure_exists().await.unwrap();
    assert_eq!(table.statements().len(), 2);
    let view = FakeDatabase::default();
    let error = documents(&view).ensure_exists().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    assert!(error.to_string().contains("Something else"), "{error}");
}

/// A collection has no end of its own here, so only the store ends.
#[tokio::test]
async fn test_store_close_invalidates_children_but_borrowed_client_stays_open() {
    let database = FakeDatabase::default();
    let store = store(&database);
    let definition = Fields::default().definition();
    let child = Collection::<Value>::open(&store, None, definition).unwrap();
    drop(child.clone());
    store.list_collections(&JsonMap::new()).await.unwrap();
    database.clear();
    store.close().await;
    let error = child.list(<_>::default()).await.unwrap_err();
    assert!(error.to_string().contains("closed"), "{error}");
    assert_eq!(database.events(), Vec::new());
}
