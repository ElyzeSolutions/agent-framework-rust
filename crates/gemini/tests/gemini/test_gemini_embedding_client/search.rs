use agent_framework_core::ToolContext;
use agent_framework_gemini::embedding::TaskType;
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, InMemoryStore, UpsertOptions,
};
use serde_json::{Value, json};

use super::{body, injected, query, task, texts, vectors};
use crate::service::{Service, map, run};

#[test]
fn test_vector_search_tool_routes_document_and_query_tasks_to_gemini() {
    let answer = || body(vectors(json!([[0.5, 0.5]])));
    let service = Service::new([answer(), answer()]);
    let fields = [
        Field::key("id", FieldType::Text),
        Field::vector("vector", 2),
    ];
    let notes = Definition::new(fields).unwrap();
    let notes = Collection::<Value>::open(&InMemoryStore::new(), "notes", notes).unwrap();
    let notes = notes.with_embedder(injected(&service));
    run(async {
        notes.ensure_exists().await.unwrap();
        let options = UpsertOptions::new().embedding(task(TaskType::RetrievalDocument));
        let note = json!({"id": "one", "vector": "A note"});
        notes.upsert_with(&[note], &options).await.unwrap();
        let search = SearchTool::new(notes)
            .embedding(query())
            .top(1)
            .build()
            .unwrap();
        let words = map(json!({"query": "Find the note"}));
        let found = search.invoke(words, ToolContext::default()).await.unwrap();
        assert!(format!("{found:?}").contains("one"));
    });
    let bodies = service.bodies();
    assert_eq!(texts(&bodies[0]), ["title: none | text: A note"]);
    assert_eq!(
        texts(&bodies[1]),
        ["task: search result | query: Find the note"]
    );
    assert!(
        bodies
            .iter()
            .all(|body| body["requests"][0]["outputDimensionality"] == 2)
    );
}
