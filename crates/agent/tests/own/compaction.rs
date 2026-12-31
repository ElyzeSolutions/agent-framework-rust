//! What the history keeps of a compaction.

use std::collections::HashSet;

use agent_framework_agent::{ChatAgent, SessionHistory};
use agent_framework_compaction::{Groups, from_groups};
use agent_framework_core::types::{ChatResponse, Content, FunctionCall, Message, Role};
use agent_framework_core::{
    AgentExt, Compaction, CompactionStrategy, History, HistoryStore, Session, Tool,
};
use agent_framework_testkit::{
    FakeClient, answer, contents, describe, in_time, saved_history, say, tool,
};

fn calls(call_id: &str) -> ChatResponse {
    answer(vec![FunctionCall::new(call_id, "work", "{}").into()])
}

fn work() -> Tool {
    tool("work", &[], |_| "worked".to_owned())
}

fn agent(client: FakeClient, tool: Tool, rule: impl CompactionStrategy + 'static) -> ChatAgent {
    let agent = ChatAgent::builder(client).tools(tool);
    let agent = agent.compaction(Compaction::new(rule));
    let history = SessionHistory::new().skip_excluded();
    agent.provider(History::new(history)).build().unwrap()
}

/// What the next run gets from the history.
async fn next_input(session: &Session) -> Vec<String> {
    let store = SessionHistory::new().skip_excluded();
    describe(&store.load(session).await.unwrap())
}

/// The places of all visible groups with a call.
fn with_calls(groups: &Groups<'_>) -> Vec<usize> {
    let groups = groups.visible();
    let is_call = |content: &Content| content.as_function_call().is_some();
    groups
        .filter(|group| group.messages().any(|one| one.contents.iter().any(is_call)))
        .map(|group| group.index())
        .collect()
}

#[tokio::test]
async fn a_message_that_compaction_hid_stays_hidden_in_the_history() {
    let hide_calls = from_groups("hide calls", |groups| {
        for index in with_calls(groups) {
            groups.exclude(index, "test");
        }
    });
    let agent = agent(
        FakeClient::new([calls("c1"), say("done")]),
        work(),
        hide_calls,
    );
    let session = Session::new();
    in_time(agent.run("go").session(&session)).await.unwrap();
    let all = [
        "user:text:go",
        "assistant:function_call:c1",
        "tool:function_result:c1",
        "assistant:text:done",
    ];
    assert_eq!(describe(&saved_history(&session)), all);
    assert_eq!(next_input(&session).await, [all[0], all[3]]);
}

/// The question is not a new message of the answer, so nobody can mark it. A summary of it would say its text two times.
#[tokio::test]
async fn a_summary_of_the_input_too_does_not_go_into_the_history() {
    let all_in_one = from_groups("all in one", |groups| {
        let old: Vec<_> = groups.visible().map(|group| group.index()).collect();
        if old.len() > 1 {
            groups.summarize(&old, "summary", "a summary", "test");
        }
    });
    let client = FakeClient::new([calls("c1"), say("done")]);
    let agent = agent(client.clone(), work(), all_in_one);
    let session = Session::new();
    in_time(agent.run("go").session(&session)).await.unwrap();
    let sent = client.requests();
    let sent = describe(sent[1].messages.visible());
    assert_eq!(sent, ["assistant:text:a summary"]);
    let expected = [
        "user:text:go",
        "assistant:function_call:c1",
        "tool:function_result:c1",
        "assistant:text:done",
    ];
    assert_eq!(next_input(&session).await, expected);
}

/// The history has the call since the run before, and nobody can mark it there. Its result alone must not go.
#[tokio::test]
async fn a_result_stays_with_a_call_of_an_older_run() {
    let hide_calls = from_groups("hide calls", |groups| {
        let is_done = |place: &usize| {
            let group = groups.get(*place).unwrap();
            !group.has_open_call()
        };
        let done: Vec<_> = with_calls(groups).into_iter().filter(is_done).collect();
        for index in done {
            groups.exclude(index, "test");
        }
    });
    let client = FakeClient::new([calls("c1"), say("done")]);
    let agent = agent(client.clone(), work().needs_approval(), hide_calls);
    let session = Session::new();
    let paused = in_time(agent.run("go").session(&session)).await.unwrap();
    let asked = contents(&paused.messages).into_iter();
    let asked = asked.filter_map(|one| one.to_approval_response(true).ok());
    let approval = Message::new(Role::USER, asked.collect());
    in_time(agent.run([approval]).session(&session))
        .await
        .unwrap();
    let sent = client.requests();
    let sent = describe(sent[1].messages.visible());
    assert!(
        !sent.contains(&"tool:function_result:c1".to_owned()),
        "{sent:?}"
    );
    let next = next_input(&session).await;
    for part in ["assistant:function_call:c1", "tool:function_result:c1"] {
        assert!(next.contains(&part.to_owned()), "{next:?}");
    }
}

/// Each run numbers its messages from the start. In the history of many runs an id must still name one message.
#[tokio::test]
async fn the_ids_of_two_runs_are_different() {
    let short = from_groups("short", |groups| {
        for index in with_calls(groups) {
            groups.summarize(&[index], "summary", "worked before", "test");
        }
    });
    let replies = [calls("c1"), say("one"), calls("c2"), say("two")];
    let agent = agent(FakeClient::new(replies), work(), short);
    let session = Session::new();
    for text in ["first", "second"] {
        in_time(agent.run(text).session(&session)).await.unwrap();
    }
    let expected = [
        "user:text:first",
        "assistant:text:worked before",
        "assistant:text:one",
        "user:text:second",
        "assistant:text:worked before",
        "assistant:text:two",
    ];
    assert_eq!(next_input(&session).await, expected);
    let history = saved_history(&session);
    let ids: Vec<_> = history
        .iter()
        .filter_map(|message| message.message_id.as_deref())
        .collect();
    // For each run the call, the result and the summary.
    assert_eq!(ids.len(), 6);
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 6);
    // A summary names what it replaces.
    let summary = agent_framework_core::transcript::Marks::read(&history[1].additional_properties);
    assert_eq!(summary.group.unwrap().summary_of_messages, ids[1..3]);
}
