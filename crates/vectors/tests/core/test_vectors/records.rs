//! A record becomes the form for a store, and comes back.

use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::StoredRecord;
use agent_framework_vectors::{
    Bits, Definition, Element, Field, FieldType, Generate, GetOptions, UpsertOptions, Vector,
};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Value, json};

use crate::support::{FakeStore, Record, assert_error, object};

fn text_definition() -> Definition {
    let fields = [
        Field::key("id", FieldType::Text).stored_as("record_id"),
        Field::data("text", FieldType::Text).stored_as("body"),
    ];
    Definition::new(fields).unwrap()
}

fn vector_definition(dimensions: usize, element: Element) -> Definition {
    let fields = [
        Field::key("id", FieldType::Text).stored_as("record_id"),
        Field::vector("vector", dimensions).element(element),
    ];
    Definition::new(fields).unwrap()
}

fn keep() -> UpsertOptions {
    UpsertOptions::keep_vectors()
}

#[tokio::test]
async fn test_bytearray_annotation_uses_normalized_binary_metadata() {
    #[derive(Serialize, Deserialize)]
    struct BinaryRecord {
        id: String,
        vector: Option<Vec<u8>>,
    }
    let store = FakeStore::of(vector_definition(24, Element::Bit));
    let record = BinaryRecord {
        id: "one".to_owned(),
        vector: Some(vec![1, 2, 3]),
    };
    store.open().upsert_with(&[record], &keep()).await.unwrap();
    let expected = Vector::Bits(Bits::from_bytes(vec![1, 2, 3]));
    assert_eq!(store.stored("one").vectors["vector"], expected);
}

#[tokio::test]
async fn test_vectorstoremodel_ignores_fields_with_defaults() {
    let store = FakeStore::new();
    let mut record = Record::with_vector("one", "hello", &[1.0, 0.0]);
    record.category = "other".to_owned();
    store
        .records()
        .upsert_with(&[record], &keep())
        .await
        .unwrap();
    assert!(!store.stored("one").values.contains_key("category"));
    let read = store.records().get(["one"]).await.unwrap();
    assert_eq!(read[0].category, "general");
}

/// Python sees the mistake when it reads the class. Rust does not know the fields of a type, so the first record shows it.
#[tokio::test]
async fn test_vectorstoremodel_rejects_required_unmapped_fields() {
    #[derive(Debug, Serialize, Deserialize)]
    struct InvalidRecord {
        id: String,
        text: String,
        required_but_unmapped: String,
    }
    let store = FakeStore::of(text_definition());
    store.put("one", "hello");
    let read = store.open::<InvalidRecord>().get(["one"]).await;
    let kind = ErrorKind::IntegrationInvalidResponse;
    assert_error(read, kind, "required_but_unmapped");
}

#[tokio::test]
async fn test_record_handler_serializes_dict_records_with_explicit_definition() {
    let store = FakeStore::of(text_definition());
    let collection = store.open::<JsonMap>();
    let record = object(json!({"id": "one", "text": "hello"}));
    collection
        .upsert(std::slice::from_ref(&record))
        .await
        .unwrap();
    let expected = object(json!({"record_id": "one", "body": "hello"}));
    assert_eq!(store.stored("one").values, expected);
    assert_eq!(collection.get(["one"]).await.unwrap(), [record]);

    let put = |values: Value| {
        store.seen().records = vec![StoredRecord {
            values: object(values),
            ..StoredRecord::default()
        }];
    };
    put(json!({"record_id": "one"}));
    let read = collection.get(["one"]).await;
    let kind = ErrorKind::IntegrationInvalidResponse;
    assert_error(read, kind, "missing required field 'body'");
    put(json!({"record_id": "one", "body": null}));
    let read = collection.get(["one"]).await.unwrap();
    assert_eq!(read, [object(json!({"id": "one", "text": null}))]);

    let written = collection
        .upsert(&[object(json!({"id": "missing-text"}))])
        .await;
    assert_error(
        written,
        ErrorKind::InvalidValue,
        "missing vector store field 'text'",
    );
}

/// In Rust serde has the place for a special form of a value.
#[tokio::test]
async fn test_record_handler_uses_registered_codecs() {
    fn upper<S: Serializer>(text: &str, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&text.to_uppercase())
    }
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct CustomRecord {
        id: String,
        #[serde(serialize_with = "upper")]
        text: String,
    }
    let record = |text: &str| CustomRecord {
        id: "one".to_owned(),
        text: text.to_owned(),
    };
    let store = FakeStore::of(text_definition());
    let collection = store.open();
    collection.upsert(&[record("hello")]).await.unwrap();
    assert_eq!(store.stored("one").values["body"], "HELLO");
    assert_eq!(collection.get(["one"]).await.unwrap(), [record("HELLO")]);
}

#[tokio::test]
async fn test_pydantic_aliases_round_trip_by_field_name() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct RenamedRecord {
        #[serde(rename = "id")]
        number: String,
        text: String,
    }
    let store = FakeStore::of(text_definition());
    let record = RenamedRecord {
        number: "one".to_owned(),
        text: "hello".to_owned(),
    };
    let collection = store.open();
    collection
        .upsert(std::slice::from_ref(&record))
        .await
        .unwrap();
    assert_eq!(store.stored("one").values["record_id"], "one");
    assert_eq!(collection.get(["one"]).await.unwrap(), [record]);
}

#[tokio::test]
async fn test_upsert_rejects_dimension_mismatches_before_connector_conversion() {
    for vector in [&[][..], &[1.0], &[1.0, 0.0, 0.0]] {
        let store = FakeStore::new();
        let records = [
            Record::with_vector("valid", "text", &[1.0, 0.0]),
            Record::with_vector("invalid", "text", vector),
        ];
        let written = store.records().upsert_with(&records, &keep()).await;
        let message = format!(
            "Record at index 1, vector field 'vector' expects 2 dimensions; got {}",
            vector.len()
        );
        assert_error(written, ErrorKind::InvalidValue, &message);
        assert_eq!(store.seen().upserts, 0);
    }
}

#[tokio::test]
async fn test_serialization_validates_all_vector_fields_and_storage_aliases() {
    let fields = [
        Field::key("id", FieldType::Text),
        Field::vector("primary", 2).stored_as("primary_vector"),
        Field::vector("secondary", 3).stored_as("secondary_vector"),
    ];
    let definition = Definition::new(fields).unwrap();
    for (name, dimensions) in [("primary", 2), ("secondary", 3)] {
        let first = json!({"id": "one", "primary": [1.0, 0.0], "secondary": [1.0, 0.0, 0.0]});
        // A record in the names of the store is fine too.
        let mut second =
            json!({"id": "two", "primary_vector": [1.0, 0.0], "secondary_vector": [1.0, 0.0, 0.0]});
        second[format!("{name}_vector")] = json!([1.0]);
        let collection = FakeStore::of(definition.clone()).open::<JsonMap>();
        let written = collection
            .upsert_with(&[object(first), object(second)], &keep())
            .await;
        let message = format!(
            "Record at index 1, vector field '{name}' expects {dimensions} dimensions; got 1"
        );
        assert_error(written, ErrorKind::InvalidValue, &message);
    }
}

#[tokio::test]
async fn test_serialization_leaves_non_dense_dimensions_to_connector() {
    let sparse = json!({"indices": [4], "values": [0.5]});
    let cases = [
        (Element::Float32, json!(null), None),
        (
            Element::Float32,
            json!("provider-side source"),
            Some(Vector::source("provider-side source")),
        ),
        (
            Element::Bit,
            json!([1, 2]),
            Some(Vector::Bits(Bits::from_bytes(vec![1, 2]))),
        ),
        (
            Element::Float32,
            sparse.clone(),
            Some(Vector::Other(sparse)),
        ),
    ];
    for (element, given, expected) in cases {
        let store = FakeStore::of(vector_definition(1536, element));
        let record = object(json!({"id": "one", "vector": given}));
        store.open().upsert_with(&[record], &keep()).await.unwrap();
        assert_eq!(store.stored("one").vectors.get("vector"), expected.as_ref());
    }
}

#[tokio::test]
async fn test_generated_binary_vectors_are_preserved() {
    let bits = |bytes: [u8; 3]| Vector::Bits(Bits::from_bytes(bytes.into()));
    let answer = bits([1, 2, 3]);
    let embedder = crate::support::FakeEmbedder::with(move |inputs| {
        Ok(inputs.iter().map(|_| answer.clone()).collect())
    });
    let store = FakeStore::of(vector_definition(24, Element::Bit));
    let collection = store.open().with_embedder(embedder);
    let source = object(json!({"id": "one", "vector": "source"}));
    collection.upsert(&[source]).await.unwrap();
    assert_eq!(store.stored("one").vectors["vector"], bits([1, 2, 3]));

    let supplied = object(json!({"id": "two", "vector": [7, 8, 9]}));
    collection
        .upsert_with(std::slice::from_ref(&supplied), &keep())
        .await
        .unwrap();
    assert_eq!(store.stored("two").vectors["vector"], bits([7, 8, 9]));
    let options = GetOptions::new().include_vectors();
    assert_eq!(
        collection.get_with(["two"], &options).await.unwrap(),
        [supplied]
    );
}

#[tokio::test]
async fn test_serialization_shape_and_embedding_failures() {
    let store = FakeStore::of(text_definition());
    let in_store_names = object(json!({"record_id": "one", "body": "hello"}));
    store
        .open()
        .upsert(std::slice::from_ref(&in_store_names))
        .await
        .unwrap();
    assert_eq!(store.stored("one").values, in_store_names);
    let written = store.open::<Value>().upsert(&[json!(1)]).await;
    assert_error(
        written,
        ErrorKind::InvalidType,
        "must serialize to mappings",
    );

    let embedder = crate::support::FakeEmbedder::new();
    let collection = FakeStore::new().records().with_embedder(embedder);
    let written = collection.upsert(&[Record::new("one", "hello")]).await;
    assert_error(written, ErrorKind::InvalidValue, "value is missing");

    let silent =
        crate::support::FakeEmbedder::with(|_| Ok(Vec::<Vector>::new().into_iter().collect()));
    let collection = FakeStore::new().records().with_embedder(silent);
    let written = collection
        .upsert(&[Record::to_embed("one", "hello", "embed")])
        .await;
    let kind = ErrorKind::IntegrationInvalidResponse;
    assert_error(written, kind, "returned 0 vectors");
    assert_eq!(Generate::default(), Generate::All);
}
