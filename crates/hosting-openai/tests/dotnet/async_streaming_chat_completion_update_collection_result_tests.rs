use agent_framework_hosting_openai::chat_completions::{
    CompletionChunks, CompletionEvent, CompletionHead,
};
use agent_framework_testkit::agent_update;

/// The texts of the chunks that a run with these updates gives before its end.
fn texts(updates: &[&str]) -> Vec<String> {
    let mut chunks = CompletionChunks::new(CompletionHead::new("agent"), false);
    let mut texts = Vec::new();
    for text in updates {
        let update = agent_update(Some("m"), vec![(*text).into()]);
        for event in chunks.update(&update).unwrap() {
            let CompletionEvent::Chunk(chunk) = event else {
                panic!("only chunks: {event:?}");
            };
            let text = chunk["choices"][0]["delta"]["content"].as_str();
            texts.push(text.unwrap().to_owned());
        }
    }
    texts
}

#[test]
fn iterate_collection_yields_updates_async() {
    assert_eq!(texts(&["test"]), ["test"]);
}

#[test]
fn iterate_collection_with_multiple_updates_yields_all_updates_async() {
    let updates = ["first", "second", "third"];
    assert_eq!(texts(&updates), updates);
}
