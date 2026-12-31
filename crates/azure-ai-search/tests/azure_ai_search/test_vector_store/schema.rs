//! The definition of the index.

use agent_framework_azure_ai_search::IndexOptions;
use agent_framework_types::{Error, ErrorKind};
use agent_framework_vectors::testing::FakeService;
use agent_framework_vectors::{Definition, Field, FieldType, GetOptions, IndexKind, Metric};
use serde_json::{Value, json};

use crate::support::{definition, definition_with, open, service, store, vector, vector_options};

fn field(index: &Value, name: &str) -> Value {
    let mut fields = index["fields"].as_array().unwrap().iter();
    fields.find(|field| field["name"] == name).unwrap().clone()
}

/// The error of a definition that the store refuses. It sends nothing.
fn refused(definition: Definition) -> Error {
    let service = FakeService::unused();
    let error = open(&store(&service), definition).map(drop).unwrap_err();
    assert!(service.seen().is_empty());
    error
}

#[test]
fn test_schema_aliases_metrics_and_two_vectors() {
    let store = store(&FakeService::unused());
    let index = store.index_definition("test-index", &definition()).unwrap();
    assert_eq!(index["name"], "test-index");
    assert_eq!(field(&index, "doc_id")["key"], true);
    assert_eq!(field(&index, "content")["searchable"], true);
    assert_eq!(field(&index, "price")["sortable"], true);
    assert_eq!(field(&index, "price")["type"], "Edm.Int64");
    assert_eq!(field(&index, "embedding")["dimensions"], 3);
    assert_eq!(field(&index, "embedding")["type"], "Collection(Edm.Single)");
    assert_eq!(field(&index, "tags")["type"], "Collection(Edm.String)");
    let search = json!({
        "algorithms": [
            {
                "name": "embedding_algorithm",
                "kind": "hnsw",
                "hnswParameters": { "metric": "cosine" },
            },
            {
                "name": "other_algorithm",
                "kind": "exhaustiveKnn",
                "exhaustiveKnnParameters": { "metric": "cosine" },
            },
        ],
        "profiles": [
            { "name": "embedding_profile", "algorithm": "embedding_algorithm" },
            { "name": "other_profile", "algorithm": "other_algorithm" },
        ],
    });
    assert_eq!(index["vectorSearch"], search);
}

#[test]
fn test_native_vectorizer_compression_config() {
    let settings = json!({
        "profiles": [
            {
                "name": "embedding_profile",
                "algorithm": "h",
                "vectorizer": "openai",
                "compression": "compressed",
            },
            { "name": "other_profile", "algorithm": "h" },
        ],
        "algorithms": [{ "name": "h", "kind": "hnsw" }],
        "compressions": [{ "name": "compressed", "kind": "scalarQuantization" }],
        "vectorizers": [{
            "name": "openai",
            "kind": "azureOpenAI",
            "azureOpenAIParameters": {
                "resourceUri": "https://example.openai.azure.com",
                "deploymentId": "embedding",
                "modelName": "text-embedding-3-small",
            },
        }],
    });
    let options = IndexOptions::new().vector_search(settings.clone());
    let store = store(&FakeService::unused()).with_index_options(options);
    let index = store.index_definition("test-index", &definition()).unwrap();
    assert_eq!(index["vectorSearch"], settings);
}

#[test]
fn test_unsupported_schema() {
    let index = |field: Field| field.index(IndexKind::from("unknown"));
    let metric = |field: Field| field.metric(Metric::Manhattan);
    for definition in [definition_with(3, index), definition_with(3, metric)] {
        assert_eq!(refused(definition.unwrap()).kind(), ErrorKind::Unsupported);
    }
}

#[test]
fn test_invalid_storage_identifier() {
    let key = Field::key("key", FieldType::Text).stored_as("id) or true");
    let error = refused(Definition::new([key]).unwrap());
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("identifiers"), "{error}");
}

#[test]
fn test_invalid_vector_field_attributes_rejected() {
    for options in [
        json!({ "sortable": true }),
        json!({ "facetable": true }),
        json!({ "analyzer_name": "standard.lucene" }),
        json!({ "analyzer_name": "" }),
        json!({ "search_analyzer_name": "standard.lucene" }),
        json!({ "index_analyzer_name": "standard.lucene" }),
        json!({ "synonym_map_names": ["synonyms"] }),
    ] {
        let error = refused(vector_options(options).unwrap());
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        let message = error.message();
        assert!(message.contains("cannot be filterable"), "{error}");
    }
}

/// The definition itself already refuses it.
#[test]
fn test_filterable_vector_field_rejected() {
    let error = definition_with(3, Field::indexed).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[tokio::test]
async fn test_vector_retrieval_schema_defaults() {
    for (options, is_retrievable) in [
        (json!({}), true),
        (json!({ "retrievable": null }), true),
        (json!({ "retrievable": true }), true),
        (json!({ "retrievable": false }), false),
        (json!({ "stored": false }), false),
        (json!({ "stored": false, "retrievable": false }), false),
        (json!({ "stored": true, "retrievable": false }), false),
        (
            json!({ "sortable": false, "facetable": false, "analyzer_name": null, "synonym_map_names": [] }),
            true,
        ),
    ] {
        let service = service();
        let store = store(&service);
        let definition = vector_options(options.clone()).unwrap();
        let index = store.index_definition("test-index", &definition).unwrap();
        let vector = field(&index, "embedding");
        assert_eq!(vector["retrievable"], is_retrievable, "{options}");
        assert_eq!(vector.get("stored"), options.get("stored"));
        let table = open(&store, definition).unwrap();
        let found = table
            .get_with(["one"], &GetOptions::new().include_vectors())
            .await;
        if is_retrievable {
            assert_eq!(found.unwrap()[0]["vector"], json!([1.0, 0.0, 0.0]));
        } else {
            let error = found.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert!(error.message().contains("retrievable"), "{error}");
            assert!(service.seen().is_empty());
        }
    }
}

#[test]
fn test_unstored_retrievable_vector_conflict() {
    let options = json!({ "stored": false, "retrievable": true });
    let error = refused(vector_options(options).unwrap());
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let expected = "stored=False require retrievable=False";
    assert!(error.message().contains(expected), "{error}");
}

#[test]
fn test_missing_vector_profile_rejected() {
    let options = IndexOptions::new().vector_search(json!({ "profiles": [] }));
    let store = store(&FakeService::unused()).with_index_options(options);
    let error = store.index_definition("test-index", &definition());
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let expected = "Missing vector search profile";
    assert!(error.message().contains(expected), "{error}");
}

#[tokio::test]
async fn test_nonretrievable_vectors() {
    let service = service();
    let definition = vector_options(json!({ "retrievable": false, "stored": false }));
    let table = open(&store(&service), definition.unwrap()).unwrap();
    let error = table.search(vector().include_vectors()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("retrievable"), "{error}");
    assert!(service.seen().is_empty());
}
