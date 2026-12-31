//! Names, values and filters as text.

use agent_framework_sql::SqlValue;
use agent_framework_sql::testing::FakeDatabase;
use agent_framework_sql_server::SqlServerStore;
use agent_framework_types::ErrorKind;
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, Filter, GetOptions, Metric,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::conftest::{definition, object, small, store, try_condition, write};

async fn condition(filter: Filter) -> (String, Vec<SqlValue>) {
    try_condition(filter).await.unwrap()
}

#[test]
fn test_identifier_rejects_invalid_or_truncated_names() {
    let database = FakeDatabase::default();
    for name in [
        "",
        "no\0identifier",
        &"a".repeat(129),
        &"\u{1f680}".repeat(65),
    ] {
        let builder = SqlServerStore::builder().connection_string("Server=unused");
        let error = builder.schema(name).build().err().unwrap();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        let opened = Collection::<Value>::open(&store(&database), name, definition());
        assert_eq!(opened.err().unwrap().kind(), ErrorKind::InvalidValue);
        let fields = [
            Field::key("id", FieldType::Text),
            Field::data("text", FieldType::Text).stored_as(name),
        ];
        let definition = Definition::new(fields).unwrap();
        assert!(Collection::<Value>::open(&store(&database), "a", definition).is_err());
    }
}

#[tokio::test]
async fn test_identifier_quotes_each_segment_including_embedded_brackets() {
    let database = FakeDatabase::default();
    for (name, quoted) in [
        (
            "s]; DROP TABLE dbo.users;--",
            "[s]]; DROP TABLE dbo.users;--]",
        ),
        ("dbo.documents", "[dbo.documents]"),
        ("it's", "[it's]"),
    ] {
        let store = store(&database);
        store
            .delete_collection(name, &<_>::default())
            .await
            .unwrap();
        let expected = format!("DROP TABLE IF EXISTS [dbo].{quoted}");
        assert_eq!(database.last().text, expected);
    }
}

#[tokio::test]
async fn test_vector_uses_native_type_and_json_values() {
    let database = FakeDatabase::with_rows(vec![vec!["a".into(), "[1.0,0.25,-0.5]".into()]]);
    let items = small(&database, vec![Field::vector("embedding", 3)]);
    items.ensure_exists().await.unwrap();
    assert!(database.last().text.contains("[embedding] VECTOR(3) NULL"));
    write(&items, &[json!({"id": "a", "embedding": [1, 0.25, -0.5]})])
        .await
        .unwrap();
    assert_eq!(database.last().values, ["a", "[1.0,0.25,-0.5]"]);
    let vectors = GetOptions::new().include_vectors();
    let read = items.get_with(["a"], &vectors).await.unwrap();
    assert_eq!(read, [json!({"id": "a", "embedding": [1.0, 0.25, -0.5]})]);
    database.clear();
    for wrong in [
        json!([1, true, 2]),
        json!([1, null, 2]),
        json!([1, 2]),
        json!("vector"),
        json!([1e40, 0, 0]),
    ] {
        let records = [json!({"id": "a", "embedding": wrong})];
        assert!(write(&items, &records).await.is_err(), "{records:?}");
    }
    assert_eq!(database.events(), Vec::new());
    for wrong in [
        SqlValue::from("\"not a vector\""),
        "[1,2]".into(),
        "[1,true,3]".into(),
        "[1e99,2,3]".into(),
        SqlValue::Bytes(b"[1,2,3]".to_vec()),
    ] {
        let database = FakeDatabase::with_rows(vec![vec!["a".into(), wrong.clone()]]);
        let items = small(&database, vec![Field::vector("embedding", 3)]);
        let error = items.get_with(["a"], &vectors).await.unwrap_err();
        let kind = ErrorKind::IntegrationInvalidResponse;
        assert_eq!(error.kind(), kind, "{wrong:?}");
    }
}

#[test]
fn test_vector_types_metrics_and_dimensions_are_restricted() {
    let database = FakeDatabase::default();
    let refused = |field: Field| {
        let fields = [Field::key("id", FieldType::Text), field];
        let definition = Definition::new(fields)?;
        Collection::<Value>::open(&store(&database), "a", definition)
    };
    for dimensions in [0, 1999] {
        assert!(refused(Field::vector("v", dimensions)).is_err());
    }
    assert!(refused(Field::vector("v", 1998).metric(Metric::DotProduct)).is_ok());
    for (field, text) in [
        (Field::vector("v", 3).element(Element::Float16), "float16"),
        (Field::vector("v", 3).metric(Metric::Manhattan), "manhattan"),
    ] {
        let error = refused(field).err().unwrap();
        assert!(error.to_string().contains(text), "{error}");
    }
}

#[tokio::test]
async fn test_typed_values_and_json_do_not_coerce_invalid_data() {
    let uid = Uuid::from_u128(1);
    let (when, micros) = ("2026-01-01T00:00:00Z", 1_767_225_600_000_000);
    let fields = || {
        vec![
            Field::data("enabled", FieldType::Bool),
            Field::data("number", FieldType::Integer),
            Field::data("when", FieldType::DateTime),
            Field::data("other", FieldType::Uuid),
            Field::data("tags", FieldType::list_of(FieldType::Json)),
        ]
    };
    let good = |changes: Value| {
        let mut record = json!({"id": "a", "enabled": false, "number": 1, "when": when, "other": uid, "tags": [1, true, null]});
        record.as_object_mut().unwrap().extend(object(changes));
        record
    };
    let database = FakeDatabase::with_rows(vec![vec![
        "a".into(),
        SqlValue::Bool(false),
        1.into(),
        SqlValue::DateTime(micros),
        SqlValue::Uuid(uid),
        "[1,true,null]".into(),
    ]]);
    let items = small(&database, fields());
    items.ensure_exists().await.unwrap();
    assert!(database.last().text.contains("[when] DATETIME2(7) NULL"));
    // The same time in another zone.
    let zone = good(json!({"when": "2026-01-01T02:00:00+02:00"}));
    write(&items, &[zone]).await.unwrap();
    let expected = [
        "a".into(),
        SqlValue::Bool(false),
        1.into(),
        SqlValue::DateTime(micros),
        SqlValue::Uuid(uid),
        SqlValue::Json(json!([1, true, null])),
    ];
    assert_eq!(database.last().values, expected);
    assert_eq!(items.get(["a"]).await.unwrap(), [good(json!({}))]);
    database.clear();
    for (wrong, text) in [
        (json!({"id": "alias "}), "end in a space"),
        (json!({"enabled": 0}), "enabled"),
        (json!({"number": true}), "number"),
        (json!({"number": 1_u64 << 63}), "number"),
        (json!({"when": "2026-01-01T00:00:00"}), "timezone"),
        (json!({"other": "1"}), "other"),
        (json!({"tags": {"a": 1}}), "tags"),
    ] {
        let error = write(&items, &[good(wrong)]).await.unwrap_err();
        assert!(error.to_string().contains(text), "{error}");
    }
    assert_eq!(database.events(), Vec::new());
}

#[tokio::test]
async fn test_filter_values_bound_and_sql_server_wildcards_escaped() {
    let injection = "'; DROP TABLE [dbo].[users]; --%_[abc]^!";
    let (text, values) = condition(Filter::contains_text("text", injection)).await;
    assert!(!text.contains(injection));
    assert!(text.contains("t.[body [text]]]") && text.contains("ESCAPE '!'"));
    let expected = "%'; DROP TABLE [[]dbo].[[]users]; --!%!_[[]abc]^!!%";
    assert_eq!(values, [expected]);
}

#[tokio::test]
async fn test_scalar_filters_bind_values_in_order() {
    let field = "count";
    for (filter, expected) in [
        (Filter::eq(field, 3), &[3][..]),
        (Filter::ne(field, 3), &[3]),
        (Filter::gt(field, 3), &[3]),
        (Filter::gte(field, 3), &[3]),
        (Filter::lt(field, 3), &[3]),
        (Filter::lte(field, 3), &[3]),
        (Filter::is_in(field, [1, 2]), &[1, 2]),
        (Filter::not_in(field, [1, 2]), &[1, 2]),
        (Filter::between(field, 1, 2), &[1, 2]),
    ] {
        let (text, values) = condition(filter).await;
        assert_eq!(text.matches('@').count(), expected.len(), "{text}");
        let places: Vec<_> = (1..=expected.len())
            .map(|number| text.find(&format!("@P{number}")).unwrap())
            .collect();
        assert!(places.is_sorted());
        let expected: Vec<_> = expected.iter().copied().map(SqlValue::Integer).collect();
        assert_eq!(values, expected);
    }
}

#[tokio::test]
async fn test_filter_groups_and_nullable_membership_are_two_valued() {
    let both = Filter::ne("id", "a").and(Filter::not_in("count", [json!(1), Value::Null]));
    let (text, values) = condition(!both).await;
    for part in [
        "NOT",
        "IS NOT NULL AND",
        "IS NULL",
        "CONVERT(VARBINARY(MAX)",
    ] {
        assert!(text.contains(part), "{text}");
    }
    assert_eq!(values, ["a".into(), SqlValue::Integer(1)]);
    let none = Vec::<Value>::new;
    let (text, _) = condition(Filter::is_in("count", none())).await;
    assert!(text.ends_with("(1 = 0))"), "{text}");
    let (text, _) = condition(Filter::not_in("count", none())).await;
    assert!(text.ends_with("(NOT (1 = 0)))"), "{text}");
}

#[tokio::test]
async fn test_equality_does_not_coerce_mismatched_types() {
    for (name, value) in [
        ("flag", json!(1)),
        ("count", json!(true)),
        ("count", json!("1")),
    ] {
        let equal = condition(Filter::eq(name, value.clone())).await;
        assert_eq!(equal, ("1 = 0".to_owned(), vec![]));
        let other = condition(Filter::ne(name, value)).await;
        assert_eq!(other, ("(NOT (1 = 0))".to_owned(), vec![]));
    }
}

#[tokio::test]
async fn test_float_filters_accept_integral_values_outside_bigint_range() {
    for filter in [
        Filter::eq("ratio", 1e20),
        Filter::ne("ratio", 1e20),
        Filter::gt("ratio", 1e20),
        Filter::gte("ratio", 1e20),
        Filter::lt("ratio", 1e20),
        Filter::lte("ratio", 1e20),
    ] {
        assert_eq!(condition(filter).await.1, [SqlValue::Float(1e20)]);
    }
    // The biggest integer of JSON here. No float is equal to it, so the question names the next one.
    let (text, values) = condition(Filter::gt("ratio", u64::MAX)).await;
    assert!(text.contains(">= @P1") || text.contains("> @P1"), "{text}");
    assert!(matches!(values[0], SqlValue::Float(number) if number > 1.8e19));
}

#[tokio::test]
async fn test_float_multi_value_filters_accept_integral_values_outside_bigint_range() {
    for filter in [
        Filter::is_in("ratio", [1e20, 1e21]),
        Filter::not_in("ratio", [1e20, 1e21]),
        Filter::between("ratio", 1e20, 1e21),
    ] {
        let expected = [1e20, 1e21].map(SqlValue::Float);
        assert_eq!(condition(filter).await.1, expected);
    }
}

#[tokio::test]
async fn test_integer_filters_reject_values_outside_bigint_range() {
    for filter in [
        Filter::eq("count", u64::MAX),
        Filter::gt("count", 1_u64 << 63),
    ] {
        let error = try_condition(filter).await.unwrap_err();
        assert!(error.to_string().contains("bigint"), "{error}");
    }
}

#[tokio::test]
async fn test_unsupported_filters_fail_explicitly() {
    use ErrorKind::{InvalidValue, Unsupported};
    for (filter, kind) in [
        (Filter::eq("text.subfield", "a"), Unsupported),
        (Filter::eq("unknown", 1), InvalidValue),
        (Filter::is_null("embedding"), Unsupported),
        (Filter::contains("tags", 1), Unsupported),
        (Filter::eq("tags", json!([1])), Unsupported),
        (Filter::gt("text", "a"), Unsupported),
        (Filter::contains_text("text", "\0"), InvalidValue),
        (
            Filter::contains_text("text", "a".repeat(4000)),
            InvalidValue,
        ),
        (Filter::between("flag", false, true), Unsupported),
        (
            Filter::new("text", "sql.raw", "'; DROP TABLE x;--"),
            Unsupported,
        ),
    ] {
        let name = format!("{filter:?}");
        let error = try_condition(filter).await.unwrap_err();
        assert_eq!(error.kind(), kind, "{name}: {error}");
    }
}

/// A filter has a limit of its own that is much smaller, so only a record can have so many values.
#[tokio::test]
async fn test_query_parameter_budget_rejects_oversized_statements() {
    let database = FakeDatabase::new(|statement| Ok(vec![vec![statement.values[0].clone()]]));
    for (count, fits) in [(1999, true), (2000, false)] {
        let names: Vec<_> = (0..count).map(|number| format!("f{number}")).collect();
        let fields = names.iter().map(|name| Field::data(name, FieldType::Bool));
        let items = small(&database, fields.collect());
        let mut record = json!({"id": "a"});
        for name in &names {
            record[name] = json!(null);
        }
        database.clear();
        match write(&items, &[record]).await {
            Ok(_) => assert!(fits),
            Err(error) => {
                assert!(!fits && error.to_string().contains("2000"), "{error}");
                assert_eq!(database.events(), Vec::new());
            }
        }
    }
}
