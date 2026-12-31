use std::sync::Arc;

use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql::{SqlValue, Statement};
use agent_framework_sql_server::SqlServerStore;
use agent_framework_types::ErrorKind;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, List, Search, UpsertOptions, Vector,
};
use serde_json::{Value, json};

fn open(database: &FakeDatabase, fields: Vec<Field>) -> Collection<Value> {
    let store = SqlServerStore::builder().database(Arc::new(database.clone()));
    let store = store.schema("s").build().unwrap();
    Collection::open(&store, "t", Definition::new(fields).unwrap()).unwrap()
}

/// The statements that make the table, without the lock at the start.
async fn created(fields: Vec<Field>) -> Vec<Statement> {
    let database = FakeDatabase::with_rows(vec![vec![SqlValue::Integer(1)]]);
    open(&database, fields).ensure_exists().await.unwrap();
    database.statements().split_off(1)
}

#[tokio::test]
async fn each_type_has_a_column() {
    let text = "NVARCHAR(MAX) COLLATE Latin1_General_100_BIN2";
    for (ty, column) in [
        (FieldType::Text, text),
        (FieldType::Integer, "BIGINT"),
        (FieldType::Float, "FLOAT(53)"),
        (FieldType::Bool, "BIT"),
        (FieldType::Uuid, "UNIQUEIDENTIFIER"),
        (FieldType::Bytes, "VARBINARY(MAX)"),
        (FieldType::Date, "DATE"),
        (FieldType::DateTime, "DATETIME2(7)"),
        (FieldType::Json, "NVARCHAR(MAX)"),
        (FieldType::list_of(FieldType::Text), "NVARCHAR(MAX)"),
    ] {
        let fields = vec![Field::key("id", FieldType::Text), Field::data("a", ty)];
        let statements = created(fields).await;
        let end = format!(
            "CREATE TABLE [s].[t] ([id] NVARCHAR(450) COLLATE Latin1_General_100_BIN2 NOT NULL PRIMARY KEY, [a] {column} NULL)"
        );
        assert_eq!(statements.len(), 1);
        assert!(
            statements[0]
                .text
                .starts_with("IF NOT EXISTS (SELECT 1 FROM sys.tables")
        );
        assert!(statements[0].text.ends_with(&end), "{}", statements[0].text);
    }
}

#[tokio::test]
async fn the_server_makes_a_missing_key() {
    for (ty, column) in [
        (FieldType::Integer, "BIGINT IDENTITY(1,1)"),
        (FieldType::Uuid, "UNIQUEIDENTIFIER DEFAULT NEWID()"),
        (
            FieldType::Text,
            "NVARCHAR(450) COLLATE Latin1_General_100_BIN2 DEFAULT CONVERT(NVARCHAR(36), NEWID())",
        ),
    ] {
        let statements = created(vec![Field::key("id", ty).auto_generated()]).await;
        let end = format!("([id] {column} NOT NULL PRIMARY KEY)");
        assert!(statements[0].text.ends_with(&end), "{}", statements[0].text);
    }
}

#[tokio::test]
async fn an_index_has_the_name_of_python() {
    let fields = vec![
        Field::key("id", FieldType::Text),
        Field::data("v", FieldType::Integer).indexed(),
    ];
    let statements = created(fields).await;
    let Statement { text, values } = &statements[1];
    // sha256 of `s`, NUL, `t`, NUL, `v`.
    let name = "af_sql_6aebbd90d90f3fa3dbf116705b6144dc";
    assert!(text.ends_with(&format!("CREATE INDEX [{name}] ON [s].[t] ([v])")));
    assert_eq!(values, &["s", "t", name]);
}

#[tokio::test]
async fn a_table_with_only_a_key_has_nothing_to_change() {
    let database = FakeDatabase::with_rows(vec![vec!["a".into()]]);
    let keys = open(
        &database,
        vec![Field::key("id", FieldType::Text).auto_generated()],
    );
    let options = UpsertOptions::keep_vectors();
    let records = [json!({"id": "a"}), json!({})];
    keys.upsert_with(&records, &options).await.unwrap();
    let texts: Vec<_> = database
        .statements()
        .into_iter()
        .map(|one| one.text)
        .collect();
    let expected = [
        "SELECT [id] FROM [s].[t] WITH (UPDLOCK, HOLDLOCK) WHERE [id] = @P1; \
         IF @@ROWCOUNT = 0 INSERT INTO [s].[t] ([id]) OUTPUT INSERTED.[id] VALUES (@P1)",
        "INSERT INTO [s].[t] OUTPUT INSERTED.[id] DEFAULT VALUES",
    ];
    assert_eq!(texts, expected);
}

/// The server would cut the value, or give an error with the value in it.
#[tokio::test]
async fn a_value_that_the_server_cannot_have_is_refused_before() {
    let fields = vec![
        Field::key("id", FieldType::Text),
        Field::data("a", FieldType::Text).indexed(),
        Field::data("b", FieldType::Date),
    ];
    let database = FakeDatabase::new(|statement| Ok(vec![vec![statement.values[0].clone()]]));
    let items = open(&database, fields);
    let options = UpsertOptions::keep_vectors();
    // Each of these signs is two units.
    let (fits, long) = ("\u{1f680}".repeat(225), "\u{1f680}".repeat(226));
    for wrong in [
        json!({"id": long, "a": "", "b": null}),
        json!({"id": "a", "a": long, "b": null}),
        json!({"id": "a", "a": "", "b": "0000-12-31"}),
    ] {
        let error = items.upsert_with(&[wrong], &options).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
    assert_eq!(database.events(), Vec::new());
    let right = json!({"id": fits, "a": fits, "b": "9999-12-31"});
    items.upsert_with(&[right], &options).await.unwrap();
}

/// The first part can use an index, and the second part sees a space at the end.
#[tokio::test]
async fn an_equal_text_has_equal_bytes() {
    let database = FakeDatabase::default();
    let items = open(
        &database,
        vec![
            Field::key("id", FieldType::Text),
            Field::data("a", FieldType::Text),
        ],
    );
    items
        .list(List::new().filter(Filter::eq("a", "x ")))
        .await
        .unwrap();
    let Statement { text, values } = database.last();
    let column = "t.[a] COLLATE Latin1_General_100_BIN2";
    let expected = format!(
        "({column} IS NOT NULL AND {column} = @P1 AND CONVERT(VARBINARY(MAX), {column}) = \
         CONVERT(VARBINARY(MAX), CONVERT(NVARCHAR(MAX), @P1)))"
    );
    assert!(text.contains(&expected), "{text}");
    assert_eq!(values[0], "x ");
}

#[tokio::test]
async fn a_vector_of_another_type_becomes_one_with_32_bits() {
    let fields = vec![Field::key("id", FieldType::Text), Field::vector("v", 3)];
    let database = FakeDatabase::default();
    let items = open(&database, fields);
    for vector in [
        Vector::F64(vec![1.0, 0.0, 0.1]),
        Vector::F32(vec![1.0, 0.0, 0.1]),
    ] {
        let _ = items.search(Search::vector(vector)).await.unwrap();
        assert_eq!(database.last().values[0], "[1.0,0.0,0.1]");
    }
}
