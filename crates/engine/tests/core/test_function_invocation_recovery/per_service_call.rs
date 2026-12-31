//! The history is saved after each model call. The record has the results until the next call saves them.

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, History, HistoryStore, Session, keys};
use agent_framework_testkit::{
    FakeClient, Fault, Requests, StrictPairs, TestAgent, contents, describe, recorded_results,
    saved_history, say,
};

use super::{NOTHING, assert_failed, calls, halts, lookup};

#[tokio::test]
async fn test_per_service_history_keeps_recovery_until_results_are_saved() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "halt"), say("done")]);
        let halt = halts("halt", "stopped");
        let agent = TestAgent::with_history(&client, std::slice::from_ref(&halt))
            .chat(StrictPairs)
            .each_call();
        let session = Session::new();
        let stopped = agent.run(&session, ["go"], is_streamed).await;
        let messages = &stopped.response().messages;
        let expected = ["assistant:function_call:c1", "tool:function_result:c1"];
        assert_eq!(describe(messages), expected);
        let last = contents(messages)[1].as_function_result().unwrap();
        assert_eq!(last.text(), "stopped");
        assert!(session.contains(keys::SETTLEMENT));

        let completed = agent.run(&session, NOTHING, is_streamed).await;
        assert_eq!(completed.response().text(), "done");
        assert_eq!(halt.call_count(), 1);
        assert!(!session.contains(keys::SETTLEMENT));
        assert_eq!(recorded_results(&session), []);
    }
}

/// Keeps each message as a text, as a file does.
struct Lines;

impl HistoryStore for Lines {
    fn id(&self) -> &'static str {
        "lines"
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        Box::pin(async {
            let lines = session.get::<Vec<String>>("lines")?.unwrap_or_default();
            let messages = lines.iter().map(|line| serde_json::from_str(line));
            Ok(messages.collect::<Result<_, _>>()?)
        })
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async {
            let lines = messages.iter().map(serde_json::to_string);
            let new: Vec<String> = lines.collect::<Result<_, _>>()?;
            session.update("lines", |lines: &mut Vec<String>| lines.extend(new))
        })
    }
}

#[tokio::test]
async fn test_file_history_retry_keeps_one_call_and_result() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "lookup"), say("done")]);
        let requests = Requests::new();
        let agent = TestAgent::new(&client, &[lookup()])
            .provider(History::new(Lines))
            .chat(Fault::at([2]))
            .chat(requests.clone())
            .each_call();
        let session = Session::new();
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "model down");
        agent.run(&session, ["go"], is_streamed).await.end.unwrap();

        let mut expected = vec![
            "user:text:go",
            "assistant:function_call:c1",
            "tool:function_result:c1",
        ];
        assert_eq!(describe(requests.last().messages.visible()), expected);
        let saved = Lines.load(&session).await.unwrap();
        expected.push("assistant:text:done");
        assert_eq!(describe(&saved), expected);
        let saved = contents(&saved);
        let id = saved[1].as_function_call().unwrap().id.clone();
        assert!(id.is_some());
        assert_eq!(id, saved[2].as_function_result().unwrap().id);
    }
}

#[tokio::test]
async fn test_per_service_history_retry_after_a_later_tool_batch_does_not_repeat_saved_messages() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([calls("c1", "lookup"), calls("c2", "lookup"), say("done")]);
        let lookup = lookup();
        let agent = TestAgent::with_history(&client, std::slice::from_ref(&lookup))
            .chat(Fault::at([3]))
            .each_call();
        let session = Session::new();
        let failed = agent.run(&session, ["go"], is_streamed).await;
        assert_failed(&failed, "model down");
        assert_eq!(lookup.call_count(), 2);
        let expected = [("c2".to_owned(), "found".to_owned(), None)];
        assert_eq!(recorded_results(&session), expected);

        let retry = agent.run(&session, ["go"], is_streamed).await;
        assert_eq!(retry.response().text(), "done");
        assert_eq!(lookup.call_count(), 2);
        let expected = [
            "user:text:go",
            "assistant:function_call:c1",
            "tool:function_result:c1",
            "assistant:function_call:c2",
            "tool:function_result:c2",
            "assistant:text:done",
        ];
        assert_eq!(describe(&saved_history(&session)), expected);
        assert!(!session.contains(keys::SETTLEMENT));
    }
}
