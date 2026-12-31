//! Records and keys.

use agent_framework_sql::testing::{Event, FakeDatabase};
use agent_framework_sql::{SqlValue, Statement};
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, GetOptions, Key, List, Order,
};
use serde_json::{Value, json};

use crate::conftest::{definition, documents, open, record, row, store, write};

fn generated(database: &FakeDatabase) -> Collection<Value> {
    let fields = [
        Field::key("id", FieldType::Integer).auto_generated(),
        Field::data("text", FieldType::Text),
        Field::vector("v", 3),
    ];
    open(database, Definition::new(fields).unwrap())
}

/// The framework sends only the last record of a key to the store. One statement changes the record or inserts it.
#[tokio::test]
async fn test_batch_upsert_preserves_duplicate_key_order_and_binds_json() {
    let database = FakeDatabase::new(|statement| Ok(vec![vec![statement.values[0].clone()]]));
    let records = [
        record("one", json!({})),
        record("two", json!({})),
        record("one", json!({"text": "updated"})),
    ];
    let keys = write(&documents(&database), &records).await.unwrap();
    assert_eq!(keys, ["one", "two", "one"].map(Key::from));
    let events = database.events();
    assert_eq!(events.first(), Some(&Event::Begin));
    assert_eq!(events.last(), Some(&Event::Commit));
    let statements = database.statements();
    assert_eq!(statements.len(), 2);
    for Statement { text, values } in &statements {
        let (update, insert) = text.split_once("; IF @@ROWCOUNT = 0 ").unwrap();
        assert!(update.starts_with("UPDATE [dbo].[documents] WITH (UPDLOCK, HOLDLOCK) SET"));
        assert!(update.ends_with("OUTPUT INSERTED.[record]]id] WHERE [record]]id] = @P1"));
        assert!(insert.starts_with("INSERT INTO [dbo].[documents] ("));
        assert!(insert.contains("OUTPUT INSERTED.[record]]id] VALUES (@P1, @P2"));
        assert!(insert.ends_with("CAST(@P7 AS VECTOR(3)))"), "{insert}");
        assert!(!text.contains("literal %_[abc]!"));
        assert_eq!(values[6], "[1.0,0.0,0.0]");
    }
    let mut texts = [&statements[0].values[1], &statements[1].values[1]].map(Clone::clone);
    texts.sort_by_key(|text| format!("{text:?}"));
    assert_eq!(texts, ["literal %_[abc]!", "updated"]);
}

#[tokio::test]
async fn test_generated_key_inserts_without_key_or_prior_lookup() {
    let database = FakeDatabase::with_rows(vec![vec![SqlValue::Integer(123)]]);
    let records = [json!({"text": "a", "v": [1, 0, 0]})];
    let keys = write(&generated(&database), &records).await.unwrap();
    assert_eq!(keys, [Key::Integer(123)]);
    let statements = database.statements();
    assert_eq!(statements.len(), 1);
    let expected = "INSERT INTO [dbo].[documents] ([text], [v]) OUTPUT INSERTED.[id] VALUES (@P1, CAST(@P2 AS VECTOR(3)))";
    assert_eq!(statements[0].text, expected);
    assert_eq!(statements[0].values, ["a", "[1.0,0.0,0.0]"]);
}

#[tokio::test]
async fn test_generated_identity_refuses_explicit_new_key() {
    let database = FakeDatabase::default();
    let records = [json!({"id": 42, "text": "a", "v": [1, 0, 0]})];
    let error = write(&generated(&database), &records).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.to_string().contains("IDENTITY"));
    let statements = database.statements();
    assert_eq!(statements.len(), 1);
    assert!(statements[0].text.contains("WITH (UPDLOCK, HOLDLOCK)"));
    assert!(!statements[0].text.contains("INSERT INTO"));
    assert_eq!(database.events().last(), Some(&Event::Rollback));
}

#[tokio::test]
async fn test_upsert_missing_key_raises_integration_response_error() {
    let database = FakeDatabase::default();
    let records = [record("one", json!({}))];
    let error = write(&documents(&database), &records).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(error.to_string().contains("inserted key"), "{error}");
}

#[tokio::test]
async fn test_get_keys_preserves_input_order_and_optional_vectors() {
    let rows = vec![
        row("two", "second", 2, "[\"b\"]"),
        row("one", "first", 1, "[\"a\"]"),
    ];
    let database = FakeDatabase::new(move |statement| {
        let mut rows = rows.clone();
        if statement.text.contains("[vector [one]]]") {
            for row in &mut rows {
                row.push("[1.0,0.0,0.0]".into());
            }
        }
        Ok(rows)
    });
    let documents = documents(&database);
    let read = documents
        .get(["one", "missing", "two", "one"])
        .await
        .unwrap();
    let ids: Vec<_> = read.iter().map(|row| row["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["one", "two", "one"]);
    assert!(read.iter().all(|row| row.get("embedding").is_none()));
    assert_eq!(read[0]["tags"], json!(["a"]));
    assert!(!database.last().text.contains("[vector [one]]]"));

    let options = GetOptions::new().include_vectors();
    let read = documents.get_with(["one"], &options).await.unwrap();
    assert_eq!(read[0]["embedding"], json!([1.0, 0.0, 0.0]));
}

#[tokio::test]
async fn test_get_delete_large_key_batches_do_not_exceed_server_parameter_budget() {
    let database = FakeDatabase::new(|statement| {
        let first = statement.values.first();
        let Some(SqlValue::Text(id)) = first.filter(|_| statement.text.starts_with("SELECT"))
        else {
            return Ok(Vec::new());
        };
        Ok(vec![row(id, "text", 0, "[]")])
    });
    let documents = documents(&database);
    let keys: Vec<_> = (0..1001)
        .map(|index| Key::Text(format!("{index:04}")))
        .collect();
    let sizes = || -> Vec<_> {
        let statements = database.statements();
        statements.iter().map(|one| one.values.len()).collect()
    };
    let read = documents.get(keys.clone()).await.unwrap();
    assert_eq!([&read[0]["id"], &read[1]["id"]], ["0000", "1000"]);
    assert_eq!(sizes(), [1000, 1]);
    database.clear();
    documents.delete(keys).await.unwrap();
    assert_eq!(sizes(), [1000, 1]);
    for statement in database.statements() {
        assert!(
            statement
                .text
                .starts_with("DELETE FROM [dbo].[documents] WHERE")
        );
    }
}

#[tokio::test]
async fn test_filtered_listing_orders_and_pages_on_server() {
    let database = FakeDatabase::default();
    let list = List::new()
        .filter(Filter::gt("count", 1))
        .order_by("text", Order::Descending)
        .skip(3)
        .top(2);
    documents(&database).list(list).await.unwrap();
    let Statement { text, values } = database.last();
    assert!(text.contains("(t.[count] IS NOT NULL AND t.[count] > @P1)"));
    assert!(text.contains("CASE WHEN t.[body [text]]] IS NULL THEN 1 ELSE 0 END"));
    assert!(text.contains("t.[body [text]]] DESC, t.[record]]id] ASC"));
    assert!(text.ends_with("OFFSET @P3 ROWS FETCH NEXT @P2 ROWS ONLY"));
    assert_eq!(values, [1, 2, 3].map(SqlValue::Integer));
}

/// The framework answers an empty list itself, so this asks the store directly.
#[tokio::test]
async fn test_closed_collection_rejects_empty_operations() {
    let database = FakeDatabase::default();
    let store = store(&database);
    let documents = Collection::<Value>::open(&store, None, definition()).unwrap();
    store.close().await;
    let (raw, options) = (documents.raw(), JsonMap::new());
    for result in [
        raw.get(&[], false, &options).await.map(drop),
        raw.upsert(Vec::new(), &options).await.map(drop),
        raw.delete(&[], &options).await,
    ] {
        assert!(result.unwrap_err().to_string().contains("closed"));
    }
    assert_eq!(database.events(), Vec::new());
}

#[tokio::test]
async fn test_decorated_records_round_trip_without_vectors_by_default() {
    #[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
    struct TypedNote {
        id: String,
        title: String,
        embedding: Option<Vec<f32>>,
    }
    let fields = [
        Field::key("id", FieldType::Text),
        Field::data("title", FieldType::Text),
        Field::vector("embedding", 3),
    ];
    let database = FakeDatabase::with_rows(vec![vec!["one".into(), "title".into()]]);
    let definition = Definition::new(fields).unwrap();
    let notes = Collection::<TypedNote>::open(&store(&database), "notes", definition).unwrap();
    let expected = TypedNote {
        id: "one".to_owned(),
        title: "title".to_owned(),
        embedding: None,
    };
    assert_eq!(notes.get(["one"]).await.unwrap(), [expected]);
}
