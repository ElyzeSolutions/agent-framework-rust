//! The exact statements, so that the default run checks them without a database.

use std::sync::Arc;

use agent_framework_duckdb::DuckDbStore;
use agent_framework_sql::SqlValue;
use agent_framework_sql::testing::FakeDatabase;
use agent_framework_types::ErrorKind;
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, Filter, List, Metric, Order, Search,
    UpsertOptions, Vector,
};
use serde_json::{Value, json};

fn definition(metric: Metric, element: Element) -> Definition {
    let fields = [
        Field::key("id", FieldType::Uuid).auto_generated(),
        Field::data("text", FieldType::Text).stored_as("a \"b\""),
        Field::data("time", FieldType::DateTime),
        Field::data("tags", FieldType::list_of(FieldType::Text)),
        Field::vector("vector", 2).element(element).metric(metric),
    ];
    Definition::new(fields).unwrap()
}

fn open(database: &FakeDatabase, definition: Definition) -> Collection<Value> {
    let builder = DuckDbStore::builder().database(Arc::new(database.clone()));
    Collection::open(&builder.build().unwrap(), "notes", definition).unwrap()
}

#[tokio::test]
async fn a_table_has_the_types_of_the_fields() {
    let database = FakeDatabase::default();
    let definition = definition(Metric::Default, Element::Float64);
    open(&database, definition).ensure_exists().await.unwrap();
    assert_eq!(
        database.last().text,
        "CREATE TABLE IF NOT EXISTS \"notes\" (\"id\" UUID PRIMARY KEY, \"a \"\"b\"\"\" VARCHAR, \"time\" TIMESTAMPTZ, \
         \"tags\" JSON, \"vector\" DOUBLE[2])"
    );
}

#[tokio::test]
async fn a_write_replaces_the_record_and_makes_the_key_itself() {
    let database = FakeDatabase::default();
    let notes = open(&database, definition(Metric::Default, Element::Float32));
    let record = json!({"text": "a", "time": "2026-01-01T01:00:00+01:00", "tags": ["b"], "vector": [1, 0.5]});
    let options = UpsertOptions::keep_vectors();
    let keys = notes.upsert_with(&[record], &options).await.unwrap();
    let statement = &database.statements()[0];
    assert_eq!(
        statement.text,
        "INSERT INTO \"notes\" (\"id\", \"a \"\"b\"\"\", \"time\", \"tags\", \"vector\") \
         VALUES (CAST($1 AS UUID), $2, CAST($3 AS TIMESTAMPTZ), $4, CAST($5 AS FLOAT[2])) \
         ON CONFLICT (\"id\") DO UPDATE SET \"a \"\"b\"\"\" = EXCLUDED.\"a \"\"b\"\"\", \"time\" = EXCLUDED.\"time\", \
         \"tags\" = EXCLUDED.\"tags\", \"vector\" = EXCLUDED.\"vector\""
    );
    let [id, text, time, tags, vector] = statement.values.as_slice() else {
        panic!("{statement:?}");
    };
    assert_eq!(json!(keys[0].to_json()), json!(uuid_of(id)));
    assert_eq!(*text, "a");
    assert_eq!(*time, "2026-01-01T00:00:00Z");
    assert_eq!(*tags, SqlValue::Json(json!(["b"])));
    assert_eq!(*vector, SqlValue::Vector(Vector::F32(vec![1.0, 0.5])));
}

fn uuid_of(value: &SqlValue) -> String {
    let SqlValue::Uuid(uuid) = value else {
        panic!("{value:?}");
    };
    uuid.to_string()
}

#[tokio::test]
async fn a_table_with_only_a_key_changes_nothing() {
    let database = FakeDatabase::default();
    let only = Definition::new([Field::key("id", FieldType::Text)]).unwrap();
    let only = open(&database, only);
    only.upsert(&[json!({"id": "a"})]).await.unwrap();
    assert_eq!(
        database.statements()[0].text,
        "INSERT INTO \"notes\" (\"id\") VALUES ($1) ON CONFLICT (\"id\") DO NOTHING"
    );
}

#[tokio::test]
async fn a_list_has_an_order_with_an_end() {
    let database = FakeDatabase::default();
    let notes = open(&database, definition(Metric::Default, Element::Float32));
    let list = List::new()
        .filter(Filter::gt("text", "a").and(Filter::ends_with("text", "50%_!")))
        .order_by("time", Order::Descending);
    notes.list(list.top(5).skip(1)).await.unwrap();
    let statement = database.last();
    assert_eq!(
        statement.text,
        "SELECT t.\"id\", t.\"a \"\"b\"\"\", t.\"time\", t.\"tags\" FROM \"notes\" t \
         WHERE ((t.\"a \"\"b\"\"\" IS NOT NULL AND t.\"a \"\"b\"\"\" > $1) \
         AND (t.\"a \"\"b\"\"\" IS NOT NULL AND t.\"a \"\"b\"\"\" LIKE $2 ESCAPE '!')) \
         ORDER BY t.\"time\" DESC NULLS LAST, t.\"id\" ASC LIMIT $3 OFFSET $4"
    );
    let (pattern, page) = (SqlValue::from("%50!%!_!!"), [5.into(), 1.into()]);
    assert_eq!(statement.values[1..], [&[pattern][..], &page].concat());
}

#[tokio::test]
async fn a_search_has_the_function_of_its_metric() {
    let angle = "CASE WHEN array_inner_product(t.\"vector\", t.\"vector\") = 0 THEN NULL \
                 ELSE array_cosine_distance(t.\"vector\", CAST($1 AS FLOAT[2])) END";
    let product = "-array_inner_product(t.\"vector\", CAST($1 AS FLOAT[2]))";
    let distance = "array_distance(t.\"vector\", CAST($1 AS FLOAT[2]))";
    for (metric, expected) in [
        (Metric::Default, angle),
        (Metric::CosineDistance, angle),
        (Metric::CosineSimilarity, angle),
        (Metric::DotProduct, product),
        (Metric::NegativeDotProduct, product),
        (Metric::EuclideanDistance, distance),
    ] {
        let database = FakeDatabase::default();
        let notes = open(&database, definition(metric, Element::Float32));
        let search = Search::vector(vec![1.0_f32, 0.0]).score_threshold(0.5);
        drop(notes.search(search).await.unwrap());
        let text = database.last().text;
        let from = format!(
            "FROM \"notes\" AS t CROSS JOIN LATERAL (SELECT {expected} AS value) AS scores \
             WHERE t.\"vector\" IS NOT NULL AND (TRUE) AND isfinite(scores.value) AND scores.value <= $2 \
             ORDER BY scores.value ASC, t.\"id\" ASC LIMIT $3 OFFSET $4"
        );
        assert!(text.ends_with(&from), "{text}");
    }
}

/// A number that is not zero for the program can be zero for the column.
#[tokio::test]
async fn a_vector_without_a_direction_is_an_error_for_a_cosine() {
    let database = FakeDatabase::default();
    let notes = open(&database, definition(Metric::Default, Element::Float32));
    let options = UpsertOptions::keep_vectors();
    for vector in [json!([0, 0]), json!([1e-60, 0]), json!([1e60, 0])] {
        let record = json!({"text": null, "time": null, "tags": null, "vector": vector});
        let error = notes.upsert_with(&[record], &options).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
    }
    assert_eq!(database.events(), Vec::new());
    let other = definition(Metric::DotProduct, Element::Float32);
    let search = Search::vector(vec![0.0_f32, 0.0]);
    let results = open(&database, other).search(search).await;
    results.unwrap().collect().await.unwrap();
}

#[tokio::test]
async fn a_vector_has_a_limit() {
    let database = Arc::new(FakeDatabase::default());
    let store = DuckDbStore::builder().database(database).build().unwrap();
    for (dimensions, is_right) in [(1, true), (100_000, true), (100_001, false)] {
        let fields = [
            Field::key("id", FieldType::Text),
            Field::vector("vector", dimensions),
        ];
        let definition = Definition::new(fields).unwrap();
        let opened = Collection::<Value>::open(&store, "notes", definition);
        assert_eq!(opened.is_ok(), is_right, "{dimensions}");
    }
}

#[cfg(not(feature = "driver"))]
#[test]
fn a_build_without_a_driver_says_it() {
    let builder = DuckDbStore::builder().environment(agent_framework_core::Environment::empty());
    let error = builder.build().err().unwrap();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.to_string().contains("feature `driver`"), "{error}");
}
