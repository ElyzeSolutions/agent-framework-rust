//! Definitions and tables.

use std::sync::Arc;

use agent_framework_sql::SqlValue;
use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql_server::SqlServerStore;
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{Collection, Definition, Field, FieldType, IndexKind};
use serde_json::Value;

use crate::conftest::{definition, store};

#[test]
fn test_fields_fail_early_if_unsupported() {
    let database = FakeDatabase::default();
    let text = || Field::key("id", FieldType::Text);
    for fields in [
        vec![text(), Field::vector("v", 3).index(IndexKind::DiskAnn)],
        vec![
            text(),
            Field::data("text", FieldType::Text).full_text_indexed(),
        ],
        vec![
            Field::key("id", FieldType::Bool),
            Field::vector("embedding", 3),
        ],
        vec![text(), Field::data("data", FieldType::Bytes).indexed()],
        vec![text(), Field::data("data", FieldType::Json).indexed()],
        vec![text(), Field::data("data", FieldType::Decimal)],
        vec![
            text(),
            Field::data("data", FieldType::Text).provider_option("sql_server.width", 10),
        ],
    ] {
        let name = format!("{fields:?}");
        let definition = Definition::new(fields).unwrap();
        let error = Collection::<Value>::open(&store(&database), "a", definition).err();
        let kind = error.unwrap().kind();
        let refused = matches!(kind, ErrorKind::Unsupported | ErrorKind::InvalidValue);
        assert!(refused, "{name}");
    }
}

#[tokio::test]
async fn test_create_check_drop_use_scoped_quoted_identifiers_and_bound_catalog_values() {
    let name = "table]'; DROP TABLE dbo.other; --";
    let schema = "schema]'; --";
    // Only the lock and the question for the table get a row.
    let found = FakeDatabase::with_rows(vec![vec![SqlValue::Integer(1)]]);
    let open = |database: &FakeDatabase| {
        let store = SqlServerStore::builder().schema(schema);
        let store = store.database(Arc::new(database.clone())).build().unwrap();
        Collection::<Value>::open(&store, name, definition()).unwrap()
    };
    open(&found).ensure_exists().await.unwrap();
    let statements = found.statements();
    let [lock, create, index] = &statements[..] else {
        panic!("{statements:?}");
    };
    assert!(lock.text.contains("sp_getapplock"));
    assert!(
        create
            .text
            .contains("CREATE TABLE [schema]]'; --].[table]]'; DROP TABLE dbo.other; --]")
    );
    assert!(create.text.contains("[record]]id]") && create.text.contains("VECTOR(3)"));
    assert!(!create.text.contains(name) && !create.text.contains(schema));
    assert_eq!(create.values, [schema, name]);
    assert!(index.text.contains("CREATE INDEX [af_sql_"));
    assert_eq!(index.values[..2], [schema, name]);

    assert!(open(&found).exists().await.unwrap());
    let missing = FakeDatabase::default();
    assert!(!open(&missing).exists().await.unwrap());
    assert_eq!(missing.last().values, [schema, name]);
    open(&found).ensure_deleted().await.unwrap();
    let expected = "DROP TABLE IF EXISTS [schema]]'; --].[table]]'; DROP TABLE dbo.other; --]";
    assert_eq!(found.last().text, expected);
}

#[tokio::test]
async fn test_store_deletion_quotes_supplied_table_name() {
    let database = FakeDatabase::with_rows(vec![vec!["table]'; --".into()]]);
    let (store, options) = (store(&database), JsonMap::new());
    let names = store.list_collections(&options).await.unwrap();
    store.delete_collection(&names[0], &options).await.unwrap();
    let expected = "DROP TABLE IF EXISTS [dbo].[table]]'; --]";
    assert_eq!(database.last().text, expected);
}
