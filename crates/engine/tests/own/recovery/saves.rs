//! A history cannot save or load. A tool that ran does not run again.

use std::sync::Arc;

use agent_framework_core::transcript::{Entry, GroupKind, GroupMark, MessageList, Origin};
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, CompactionStrategy, History, HistoryStore, Session, keys};
use agent_framework_engine::LOCAL_HISTORY_CONVERSATION;
use agent_framework_testkit::{
    FakeClient, Fault, Requests, TestAgent, answer, describe, recorded_results, say,
};

use super::{Broken, Strict, call, gives};

const WHOLE: [&str; 4] = [
    "user:text:go",
    "assistant:function_call:1",
    "tool:function_result:1",
    "assistant:text:done",
];

/// A call, and enough answers for a second try.
fn model() -> FakeClient {
    FakeClient::new([answer(vec![call("1", "lookup")]), say("done"), say("done")])
}

#[tokio::test]
async fn a_failed_save_at_the_end_of_a_run_keeps_the_results() {
    for is_streamed in [false, true] {
        let disk = Broken::new(&[], &[1]);
        let lookup = gives("lookup", "found");
        let agent = TestAgent::new(&model(), std::slice::from_ref(&lookup))
            .provider(History::new(disk.clone()))
            .provider(Strict);
        let session = Session::new();
        let error = agent.run(&session, ["go"], is_streamed).await.end;
        assert_eq!(error.unwrap_err().to_string(), "disk is full");
        assert_eq!(recorded_results(&session).len(), 1);

        agent.run(&session, ["go"], is_streamed).await.end.unwrap();
        assert_eq!(lookup.call_count(), 1);
        assert_eq!(describe(&disk.messages()), WHOLE);
        assert!(!session.contains(keys::SETTLEMENT));
    }
}

/// The history fails around one model call of a run that saves after each one. A second try gives the same history as a good run.
#[tokio::test]
async fn a_failure_at_each_save_and_load_can_be_repeated() {
    let faults: [(&[usize], &[usize], u32); 4] = [
        // The number at the end says how often the tool ran before the error.
        (&[1], &[], 0),
        (&[2], &[], 1),
        (&[], &[1], 0),
        (&[], &[2], 1),
    ];
    for is_streamed in [false, true] {
        for (loads, saves, ran) in faults {
            let disk = Broken::new(loads, saves);
            let lookup = gives("lookup", "found");
            // The model asks for the tool until it sees a result.
            let client = FakeClient::new([(); 4].map(|()| {
                agent_framework_testkit::Reply::decide(|request| {
                    let sent = agent_framework_testkit::results(request.messages.visible());
                    if sent.is_empty() {
                        answer(vec![call("1", "lookup")])
                    } else {
                        say("done")
                    }
                })
            }));
            let agent = TestAgent::new(&client, std::slice::from_ref(&lookup))
                .provider(History::new(disk.clone()))
                .provider(Strict)
                .each_call();
            let session = Session::new();
            let error = agent.run(&session, ["go"], is_streamed).await.end;
            assert!(error.unwrap_err().to_string().starts_with("disk"));
            assert_eq!(lookup.call_count(), ran);

            agent.run(&session, ["go"], is_streamed).await.end.unwrap();
            assert_eq!(lookup.call_count(), 1, "{loads:?} {saves:?}");
            assert_eq!(describe(&disk.messages()), WHOLE, "{loads:?} {saves:?}");
            assert!(!session.contains(keys::SETTLEMENT));
        }
    }
}

/// No history saves the input. In Python the record then stays for ever, and each later request has the old calls two times.
#[tokio::test]
async fn a_good_run_ends_the_record_when_the_history_saves_no_input() {
    for saves_each_call in [false, true] {
        let mut answers_only = History::new(Broken::default());
        answers_only.save_input = false;
        let client =
            FakeClient::new([answer(vec![call("1", "lookup")]), say("done"), say("again")]);
        let mut agent = TestAgent::new(&client, &[gives("lookup", "found")])
            .provider(answers_only)
            .chat(Fault::at([2]));
        agent.saves_each_call = saves_each_call;
        let session = Session::new();
        assert!(agent.run(&session, ["go"], false).await.end.is_err());
        agent.run(&session, ["go"], false).await.end.unwrap();
        assert!(!session.contains(keys::SETTLEMENT));
    }
}

/// A history that gives other messages each time. The first model call must use what the agent prepared.
#[derive(Clone, Default)]
struct Moving(Broken);

impl HistoryStore for Moving {
    fn id(&self) -> &'static str {
        "moving"
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        Box::pin(async {
            self.0.load(session).await?;
            let number = self.0.0.lock().unwrap().loads;
            Ok(vec![Message::assistant(format!("snapshot-{number}"))])
        })
    }

    fn save<'a>(&'a self, _: &'a Session, _: &'a [Message]) -> BoxFuture<'a, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }
}

#[tokio::test]
async fn the_first_model_call_uses_the_history_that_the_agent_prepared() {
    for is_streamed in [false, true] {
        let client = FakeClient::new([say("done")]);
        let moving = Moving::default();
        let agent = TestAgent::new(&client, &[])
            .provider(History::new(moving.clone()))
            .each_call();
        let played = agent.run(&Session::new(), ["Continue"], is_streamed).await;
        assert!(played.end.is_ok());
        assert_eq!(moving.0.0.lock().unwrap().loads, 1);
        let requests = client.requests();
        let expected = ["assistant:text:snapshot-1", "user:text:Continue"];
        assert_eq!(describe(requests[0].messages.visible()), expected);
    }
}

/// The mark of a local conversation is only for the loop.
#[tokio::test]
async fn nobody_sees_the_mark_of_a_local_conversation() {
    for is_streamed in [false, true] {
        let client = model();
        let agent = TestAgent::with_history(&client, &[gives("lookup", "found")]).each_call();
        let session = Session::new();
        let played = agent.run(&session, ["go"], is_streamed).await;
        assert_eq!(played.response().conversation_id, None);
        let ids = played.updates.iter().map(|update| &update.conversation_id);
        assert!(ids.into_iter().all(Option::is_none));
        assert_eq!(session.service_id(), None);
        let requests = client.requests();
        assert_eq!(requests.len(), 2);
        let ids = requests.iter().map(|one| &one.options.conversation_id);
        assert!(ids.into_iter().all(Option::is_none));
        let text = serde_json::to_string(&session).unwrap();
        assert!(!text.contains(LOCAL_HISTORY_CONVERSATION));
    }
}

/// Hides the first message behind a summary.
struct Summarize;

impl CompactionStrategy for Summarize {
    fn name(&self) -> &'static str {
        "summarize"
    }

    fn compact<'a>(&'a self, messages: &'a mut MessageList) -> BoxFuture<'a, Result<bool>> {
        let mut mark = GroupMark::new("summary", GroupKind::AssistantText, 0, false);
        mark.summary_of_messages = vec!["old".to_owned()];
        let mut summary = Entry::new(Message::assistant("a summary"), Origin::Run);
        summary.marks.group = Some(mark);
        messages.entries_mut().insert(0, summary);
        Box::pin(std::future::ready(Ok(true)))
    }
}

/// A summary is only for the model. The history has the messages themselves.
#[tokio::test]
async fn a_summary_does_not_go_into_the_history() {
    let disk = Broken::default();
    let requests = Requests::new();
    let client = model();
    let mut agent = TestAgent::new(&client, &[gives("lookup", "found")])
        .provider(History::new(disk.clone()))
        .chat(requests)
        .each_call();
    agent.compaction.strategy = Some(Arc::new(Summarize));
    agent.run(&Session::new(), ["go"], false).await.end.unwrap();
    let sent = describe(client.requests()[1].messages.visible());
    assert_eq!(sent[0], "assistant:text:a summary");
    assert_eq!(describe(&disk.messages()), WHOLE);
}
