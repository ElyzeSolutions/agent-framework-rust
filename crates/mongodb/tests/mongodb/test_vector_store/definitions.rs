//! What a definition must look like.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::{Definition, Field, FieldType};
use serde_json::json;

use crate::fixtures::{collection, last, open, text_index};

/// Python makes the same name. The number is the start of `sha256("test\0dense_image")`.
#[tokio::test]
async fn test_model_validation_and_index_mapping() {
    let (fake, table) = collection().await;
    table.ensure_exists().await.unwrap();
    let models = fake.commands("createSearchIndexes");
    let model = |place: usize| {
        let models = models[place].get_array("indexes").unwrap();
        models[0].as_document().unwrap().clone()
    };
    assert_eq!(model(0).get_str("name").unwrap(), "text_vector_index");
    assert_eq!(*model(0).get_document("definition").unwrap(), text_index());
    let generated = model(1);
    let generated = generated.get_str("name").unwrap();
    assert_eq!(generated, "af_dense_image_777cd8bce00e");
}

#[tokio::test]
async fn test_non_key_fields_cannot_use_reserved_id_storage_name() {
    for field in [
        Field::data("value", FieldType::Text),
        Field::vector("value", 2),
    ] {
        let fields = [Field::key("id", FieldType::Integer), field.stored_as("_id")];
        let definition = Definition::new(fields).unwrap();
        let (fake, table) = open("reserved_id", definition).await;
        let error = table.map(drop).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        let text = error.to_string();
        assert!(text.contains("reserves storage name '_id'"), "{text}");
        assert_eq!(fake.seen().len(), 0);
    }
}

#[tokio::test]
async fn test_duplicate_resolved_index_names_fail_before_client_access() {
    let name = "duplicate_indexes";
    let one = Definition::new([
        Field::key("id", FieldType::Integer),
        Field::vector("first", 2),
    ]);
    let (fake, table) = open(name, one.unwrap()).await;
    table.unwrap().ensure_exists().await.unwrap();
    let command = last(&fake, "createSearchIndexes");
    let model = command.get_array("indexes").unwrap()[0]
        .as_document()
        .unwrap();
    let default = model.get_str("name").unwrap();

    for is_default in [false, true] {
        let shared = if is_default { default } else { "shared" };
        let options = json!({ "index_name": shared });
        let first = Field::vector("first", 2);
        let first = if is_default {
            first
        } else {
            first.provider_option("mongodb", options.clone())
        };
        let definition = Definition::new([
            Field::key("id", FieldType::Integer),
            first,
            Field::vector("second", 2).provider_option("mongodb", options),
        ]);
        let (fake, table) = open(name, definition.unwrap()).await;
        let error = table.map(drop).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        let text = error.to_string();
        assert!(text.contains("vector index names must be unique"), "{text}");
        assert_eq!(fake.seen().len(), 0);
    }
}

#[tokio::test]
async fn test_invalid_dimensions_rejected() {
    let fields = [
        Field::key("id", FieldType::Text),
        Field::vector("vector", 8193),
    ];
    let (fake, table) = open("test", Definition::new(fields).unwrap()).await;
    let error = table.map(drop).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("dimensions"), "{error}");
    assert_eq!(fake.seen().len(), 0);
}
