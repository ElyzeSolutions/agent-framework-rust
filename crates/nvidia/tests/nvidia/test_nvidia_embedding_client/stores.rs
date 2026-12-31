//! The client together with a vector store.

use agent_framework_core::ToolContext;
use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, GetOptions, InMemoryStore, UpsertOptions, Vector,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::service::{Service, client_of, passage};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Note {
    id: String,
    vector: Option<Vector>,
}

fn note(id: impl Into<String>, text: impl Into<String>) -> Note {
    let vector = Some(Vector::source(text));
    Note {
        id: id.into(),
        vector,
    }
}

async fn notes(service: &Service) -> Collection<Note> {
    let fields = [
        Field::key("id", FieldType::Text),
        Field::vector("vector", 3),
    ];
    let definition = Definition::new(fields).unwrap();
    let notes = Collection::open(&InMemoryStore::new(), "notes", definition);
    let notes = notes.unwrap().with_embedder(client_of(service));
    notes.ensure_exists().await.unwrap();
    notes
}

#[tokio::test]
async fn test_vector_search_tool_routes_passage_and_query_to_nvidia() {
    let service = Service::one();
    let notes = notes(&service).await;
    let options = UpsertOptions::new().embedding(passage());
    let one = [note("one", "NIM hosts models")];
    notes.upsert_with(&one, &options).await.unwrap();
    let query = EmbeddingOptions::new().with("input_type", "query");
    let tool = SearchTool::new(notes).embedding(query).top(1);
    let Value::Object(arguments) = json!({"query": "What hosts models?"}) else {
        unreachable!()
    };
    let tool = tool.build().unwrap();
    tool.invoke(arguments, ToolContext::default())
        .await
        .unwrap();

    let sent = service.bodies();
    assert_eq!(sent.len(), 2);
    for (body, kind) in sent.iter().zip(["passage", "query"]) {
        assert_eq!(body["input_type"], kind);
        assert_eq!(body["dimensions"], 3);
    }
}

#[tokio::test]
async fn test_upsert_larger_than_the_batch_limit() {
    let service = Service::counting(None);
    let notes = notes(&service).await;
    let records: Vec<_> = (0..300)
        .map(|it| note(it.to_string(), format!("note {it}")))
        .collect();
    let options = UpsertOptions::new().embedding(passage());
    notes.upsert_with(&records, &options).await.unwrap();
    assert_eq!(service.sizes(), [256, 44]);
    let options = GetOptions::new().include_vectors();
    let stored = notes.get_with(["0", "299"], &options).await.unwrap();
    let vectors = stored.iter().map(|it| it.vector.as_ref().unwrap().to_f32());
    let expected = [Some(vec![0.0, 0.0, 0.0]), Some(vec![299.0, 0.0, 0.0])];
    assert_eq!(vectors.collect::<Vec<_>>(), expected);
}
