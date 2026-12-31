use agent_framework_testkit::ScriptedAgent;
use serde_json::json;

use crate::server::{id, kinds, streamed, text, with_conversations};

const WORDS: &str = "This is the answer";

fn expected() -> Vec<(String, String)> {
    vec![
        ("user".into(), "Hi".into()),
        ("assistant".into(), WORDS.into()),
    ]
}

#[tokio::test]
async fn create_conversation_and_response_non_streaming_non_background_updates_conversation_with_output_async()
 {
    let site = with_conversations(ScriptedAgent::saying(WORDS));
    let conversation = site.new_conversation().await;
    let answer = site
        .respond(json!({"input": "Hi", "conversation": conversation}))
        .await;
    assert_eq!(answer["status"], "completed");
    assert_eq!(text(&answer), WORDS);
    assert_eq!(site.items(&conversation).await, expected());
}

#[tokio::test]
async fn create_conversation_and_response_streaming_non_background_updates_conversation_with_output_async()
 {
    let site = with_conversations(ScriptedAgent::streaming(&["This is ", "the answer"]));
    let conversation = site.new_conversation().await;
    let events = site
        .stream(json!({"input": "Hi", "conversation": conversation}))
        .await;
    assert_eq!(kinds(&events)[0], "response.created");
    assert_eq!(streamed(&events), WORDS);
    assert_eq!(site.items(&conversation).await, expected());
}

#[tokio::test]
async fn create_conversation_and_response_non_streaming_background_updates_conversation_when_complete_async()
 {
    let site = with_conversations(ScriptedAgent::saying(WORDS));
    let conversation = site.new_conversation().await;
    let body = json!({"input": "Hi", "conversation": conversation, "background": true});
    let begun = site.post("/responses", &body).await;
    assert_eq!(begun.status, 202);
    let begun = begun.json();
    assert_eq!(begun["status"], "queued");
    let answer = site.end_of(&id(&begun)).await;
    assert_eq!(answer["status"], "completed");
    assert_eq!(text(&answer), WORDS);
    assert_eq!(site.items(&conversation).await, expected());
}

#[tokio::test]
async fn create_conversation_and_response_streaming_background_updates_conversation_when_complete_async()
 {
    let site = with_conversations(ScriptedAgent::saying(WORDS));
    let conversation = site.new_conversation().await;
    let body = json!({"input": "Hi", "conversation": conversation, "background": true});
    let events = site.stream(body).await;
    assert_eq!(
        kinds(&events)[..3],
        [
            "response.created",
            "response.queued",
            "response.in_progress"
        ]
    );
    assert_eq!(kinds(&events).last(), Some(&"response.completed"));
    assert_eq!(site.items(&conversation).await, expected());
}
