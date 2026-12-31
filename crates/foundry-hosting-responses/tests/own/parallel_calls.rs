//! The history of the host at a service that has no items but messages.

use agent_framework_openai::completions::OpenAiChatCompletionClient;
use agent_framework_testkit::{FakeClient, answer, say, tool};
use serde_json::{Value, json};

use crate::support::models::{chat, shared};
use crate::support::{Caller, call, host_of, text};

/// The host keeps one item for each call, and the next turn makes a message of each one. Chat Completions refuses a call whose result does
/// not follow directly, so its client sends the calls of one answer as one message.
#[tokio::test]
async fn parallel_calls_of_the_history_fit_the_chat_completions_api() {
    let calls = vec![
        text("I look at both."),
        call("call_a", "look", json!({})),
        call("call_b", "look", json!({})),
    ];
    let model = FakeClient::new([
        answer(calls),
        say("Both are fine."),
        say("You are welcome."),
    ]);
    let look = tool("look", &[], |_| "found".to_owned());
    let agent = chat(&model).tools([look]).build().unwrap();
    let caller = Caller::local(host_of(shared(agent)));
    let first = caller.say("Look at both.", false).await;
    first.complete();
    caller.follow("Thanks.", false, &first).await.complete();

    let next = model.requests().pop().unwrap();
    // The host itself has not joined them.
    let of_calls = next.messages.visible();
    let of_calls =
        of_calls.filter(|it| it.contents.iter().any(|it| it.as_function_call().is_some()));
    assert_eq!(of_calls.count(), 2);

    let client = OpenAiChatCompletionClient::builder()
        .model("test-model")
        .api_key("test-key");
    let sent = client.build().unwrap().prepare(&next).unwrap().messages;
    let roles: Vec<_> = sent.iter().map(|it| it["role"].as_str().unwrap()).collect();
    let place = sent.iter().position(|it| it.get("tool_calls").is_some());
    let place = place.unwrap();
    assert_eq!(
        roles[place..],
        ["assistant", "tool", "tool", "assistant", "user"]
    );
    let ids = |list: &[Value], name: &str| -> Vec<String> {
        let ids = list.iter().map(|it| it[name].as_str().unwrap().to_owned());
        ids.collect()
    };
    let calls = sent[place]["tool_calls"].as_array().unwrap();
    assert_eq!(ids(calls, "id"), ["call_a", "call_b"]);
    let results = &sent[place + 1..place + 3];
    assert_eq!(ids(results, "tool_call_id"), ["call_a", "call_b"]);
}
