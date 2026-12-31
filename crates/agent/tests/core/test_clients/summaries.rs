//! Two strategies one after the other: one in a middleware, and then the one of the run.

use agent_framework_compaction::ToolResultCompactionStrategy;
use agent_framework_core::types::{Message, Role};
use agent_framework_core::{ChatContext, MiddlewareSet, from_fn};
use agent_framework_testkit::{FakeClient, Logs, Play, answer, options, results, say};

use super::{Compacts, all, direct, shown, summarizer, weather, weather_call};
use crate::support::assistant;

/// The tool results that the first strategy joined are in the summary of the second one, also when that one has the message of the person.
/// Python takes back the second summary then.
#[tokio::test]
async fn test_function_loop_reconciles_nested_compaction_summaries() {
    for role in [Role::SYSTEM, Role::USER] {
        let call = |call_id, location| answer(vec![weather_call(call_id, location)]);
        let client = FakeClient::new([
            call("call_1", "London"),
            call("call_2", "Paris"),
            say("done"),
        ]);
        let compacts = Compacts::new(ToolResultCompactionStrategy::new(1));
        let play = Play::new(&client, options(&[weather()]))
            .messages(vec![Message::new(role, vec!["Weather request".into()])])
            .config(|config| {
                config.limits.model_calls = 3;
                config.compaction = summarizer(2);
                config.middleware = MiddlewareSet::new().with_chat(compacts);
            });
        let end = play.whole().await.unwrap();
        let shown = shown(&end);
        assert_eq!(shown.iter().filter(|text| *text == "SUMMARY").count(), 1);
        assert!(!shown.iter().any(|text| text.starts_with("[Tool results:")));
        // The answer has what the model and the tools said, and no summary.
        let expected = [
            ("call_1", "Weather in London: sunny"),
            ("call_2", "Weather in Paris: sunny"),
        ];
        assert_eq!(results(&end.response.messages), expected);
        assert_eq!(end.response.messages.last().unwrap().text(), "done");
    }
}

#[tokio::test]
async fn test_chat_middleware_reconciles_nested_compaction_summaries() {
    let client = FakeClient::default();
    let compacts = Compacts::new(ToolResultCompactionStrategy::new(1));
    let result = |call_id, text| {
        let result = agent_framework_core::types::Content::function_result(call_id, text);
        Message::tool(vec![result])
    };
    let call = |call_id, place| Message::new(Role::ASSISTANT, vec![weather_call(call_id, place)]);
    let messages = vec![
        Message::user("request"),
        call("call_1", "first"),
        result("call_1", "first result"),
        call("call_2", "second"),
        result("call_2", "second result"),
        assistant("latest"),
    ];
    let play = direct(&client).messages(messages).config(|config| {
        config.compaction = summarizer(1);
        config.middleware = MiddlewareSet::new().with_chat(compacts);
    });
    let end = play.whole().await.unwrap();
    assert_eq!(shown(&end), ["SUMMARY", "latest"]);
}

/// The summary has text that is for one call only, so the run must not keep it. The log says so: each later call pays for a summary again.
#[tokio::test]
async fn test_chat_middleware_does_not_persist_summary_of_middleware_messages() {
    let insert = from_fn(|context: &mut ChatContext, next| {
        let messages = &mut context.request.messages;
        messages.insert(1, Message::user("ephemeral middleware context"));
        Box::pin(async move { next.run(context).await })
    });
    let client = FakeClient::default();
    let texts = ["original request", "old response", "latest request"];
    let messages = vec![
        Message::user(texts[0]),
        assistant(texts[1]),
        Message::user(texts[2]),
    ];
    let logs = Logs::start();
    let play = direct(&client).messages(messages).config(|config| {
        config.compaction = summarizer(1);
        config.middleware = MiddlewareSet::new().with_chat(insert);
    });
    let end = play.whole().await.unwrap();
    let sent = client.requests();
    let sent: Vec<_> = sent[0].messages.visible().map(Message::text).collect();
    assert_eq!(sent, ["SUMMARY", "latest request"]);
    assert_eq!(all(&end), texts);
    assert_eq!(shown(&end), texts);
    let [warning] = logs.warnings().try_into().unwrap();
    assert!(
        warning.contains("Rejected 1 compaction summary message"),
        "{warning}"
    );
}
