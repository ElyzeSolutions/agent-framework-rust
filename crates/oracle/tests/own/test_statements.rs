//! The exact statements and the limits, so that the default run checks them without a database.

use std::sync::Arc;

use agent_framework_core::Environment;
use agent_framework_oracle::OracleStore;
use agent_framework_sql::testing::FakeDatabase;
use agent_framework_types::ErrorKind;
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, Filter, List, Metric, Search, UpsertOptions,
};
use serde_json::{Value, json};

fn definition(metric: Metric) -> Definition {
    let fields = [
        Field::key("id", FieldType::Integer),
        Field::data("text", FieldType::Text).stored_as("a \"b\""),
        Field::data("share", FieldType::Float),
        Field::data("flag", FieldType::Bool),
        Field::vector("vector", 2)
            .element(Element::Int8)
            .metric(metric),
    ];
    Definition::new(fields).unwrap()
}

fn open(database: &FakeDatabase, definition: Definition) -> Collection<Value> {
    let builder = OracleStore::builder().database(Arc::new(database.clone()));
    Collection::open(&builder.build().unwrap(), "NOTES", definition).unwrap()
}

#[tokio::test]
async fn a_table_has_the_types_of_the_fields() {
    let database = FakeDatabase::with_rows(vec![vec![1.into()]]);
    let notes = open(&database, definition(Metric::Default));
    notes.ensure_exists().await.unwrap();
    assert_eq!(
        database.statements()[0].text,
        "CREATE TABLE IF NOT EXISTS \"NOTES\" (\"id\" NUMBER(19,0) PRIMARY KEY, \"a \"\"b\"\"\" VARCHAR2(4000 BYTE), \
         \"share\" BINARY_DOUBLE, \"flag\" NUMBER(1,0), \"vector\" VECTOR(2, INT8))"
    );
}

/// The driver takes the values of a batch by their place, so each placeholder is in the text once.
#[tokio::test]
async fn a_write_names_each_placeholder_once() {
    let database = FakeDatabase::default();
    let notes = open(&database, definition(Metric::Default));
    let record = json!({"id": 1, "text": null, "share": null, "flag": null, "vector": null});
    let options = UpsertOptions::keep_vectors();
    notes.upsert_with(&[record], &options).await.unwrap();
    assert_eq!(
        database.last().text,
        "MERGE INTO \"NOTES\" target USING (SELECT :1 AS \"id\", :2 AS \"a \"\"b\"\"\", :3 AS \"share\", :4 AS \"flag\", \
         :5 AS \"vector\" FROM DUAL) source ON (target.\"id\" = source.\"id\") \
         WHEN MATCHED THEN UPDATE SET target.\"a \"\"b\"\"\" = source.\"a \"\"b\"\"\", target.\"share\" = source.\"share\", \
         target.\"flag\" = source.\"flag\", target.\"vector\" = source.\"vector\" \
         WHEN NOT MATCHED THEN INSERT (\"id\", \"a \"\"b\"\"\", \"share\", \"flag\", \"vector\") \
         VALUES (source.\"id\", source.\"a \"\"b\"\"\", source.\"share\", source.\"flag\", source.\"vector\")"
    );
}

#[tokio::test]
async fn a_search_names_its_distance() {
    for (metric, name) in [
        (Metric::Default, "COSINE"),
        (Metric::CosineDistance, "COSINE"),
        (Metric::EuclideanSquaredDistance, "EUCLIDEAN_SQUARED"),
        (Metric::Manhattan, "MANHATTAN"),
    ] {
        let database = FakeDatabase::default();
        let notes = open(&database, definition(metric));
        let search = Search::vector(vec![1.0_f32, 0.0]);
        let results = notes.search(search).await.unwrap();
        results.collect().await.unwrap();
        let text = database.last().text;
        let distance = format!("VECTOR_DISTANCE(t.\"vector\", :1, {name})");
        assert!(text.contains(&distance), "{text}");
    }
}

#[tokio::test]
async fn a_text_that_is_too_long_is_an_error_before_the_server() {
    let database = FakeDatabase::default();
    let fields = [
        Field::key("id", FieldType::Text),
        Field::data("text", FieldType::Text),
        Field::vector("vector", 2),
    ];
    let notes = open(&database, Definition::new(fields).unwrap());
    let options = UpsertOptions::keep_vectors();
    // The server counts bytes.
    for (id, text, fits) in [
        ("é".repeat(256), "é".repeat(2000), true),
        ("é".repeat(257), "a".to_owned(), false),
        ("a".to_owned(), "é".repeat(2001), false),
    ] {
        let record = json!({"id": id, "text": text, "vector": [1, 0]});
        match notes.upsert_with(&[record], &options).await {
            Ok(_) => assert!(fits),
            Err(error) => {
                assert!(!fits && error.to_string().contains("UTF-8 bytes"));
                // A text of a person does not get into a log.
                assert!(!format!("{error:?}").contains("éé"));
            }
        }
    }
    let filter = Filter::contains_text("text", "a".repeat(4000));
    let error = notes.list(List::new().filter(filter)).await.unwrap_err();
    assert!(error.to_string().contains("LIKE patterns"), "{error}");
}

/// A part could else say something about another part, for example where the server is.
#[test]
fn a_part_of_the_address_cannot_change_another_one() {
    let environment = |name: &str, value: &str| {
        let start = Environment::empty().with("ORACLE_HOST", "host");
        let builder = OracleStore::builder().environment(start.with(name, value));
        builder.build().map(drop)
    };
    environment("ORACLE_SERVICE_NAME", "service.example").unwrap();
    environment("ORACLE_PORT", "1522").unwrap();
    for (name, value) in [
        ("ORACLE_HOST", "host/other?wallet_location=/x"),
        ("ORACLE_HOST", "a,b"),
        ("ORACLE_SERVICE_NAME", "a)(HOST=evil"),
        ("ORACLE_PROTOCOL", "tcp://evil"),
        ("ORACLE_PORT", "70000"),
        ("ORACLE_TCP_CONNECT_TIMEOUT", "0"),
        ("ORACLE_TCP_CONNECT_TIMEOUT", "-1"),
    ] {
        let error = environment(name, value).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{name}: {error}");
    }
}
