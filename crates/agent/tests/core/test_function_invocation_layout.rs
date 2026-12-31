//! A person answers and writes a text next to it. The history of the agent must stay one that a service accepts.

use agent_framework_agent::{ChatAgent, FileHistory, SessionHistory};
use agent_framework_compaction::SlidingWindowStrategy;
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{
    AgentExt, Compaction, History, IntoMessages, MiddlewareSet, Session, Tool,
};
use agent_framework_engine::answer_to;
use agent_framework_testkit::{
    FakeClient, Requests, StrictPairs, answer, contents, describe, say, tool,
};
use serde_json::json;

use crate::support::{approvals, play};

const GUARDED: &str = "guarded";

fn call(call_id: &str, name: &str) -> Content {
    Content::function_call(call_id, name, "{}")
}

fn user(contents: Vec<Content>) -> Message {
    Message::new(Role::USER, contents)
}

/// Runs this input and more turns after it. No turn may fail.
async fn goes_on(
    agent: &ChatAgent,
    session: &Session,
    resume: impl IntoMessages + Send,
    turns: u32,
    is_streamed: bool,
) {
    let run = agent.run(resume).session(session);
    assert_eq!(play(run, is_streamed).await.unwrap().text(), "done");
    for turn in 1..=turns {
        let run = agent.run(format!("next {turn}")).session(session);
        let next = play(run, is_streamed).await.unwrap();
        assert_eq!(next.text(), format!("again {turn}"));
    }
}

#[tokio::test]
async fn test_approval_resume_with_text_leaves_a_session_that_accepts_later_turns() {
    for store in ["memory", "file", "per_service_call", "compaction"] {
        for layout in ["one_message", "response_then_text", "text_then_response"] {
            for is_streamed in [false, true] {
                resumes(store, layout, is_streamed).await;
            }
        }
    }
}

async fn resumes(store: &str, layout: &str, is_streamed: bool) {
    let guarded = tool(GUARDED, &[], |_| "ok".to_owned()).needs_approval();
    let folder = tempfile::tempdir().unwrap();
    let requests = Requests::new();
    let texts = ["done", "again 1", "again 2", "again 3"].map(say);
    let first = answer(vec![call("c1", GUARDED)]);
    let client = FakeClient::new([first].into_iter().chain(texts));
    let middleware = MiddlewareSet::new().with_chat(requests.clone());
    let mut agent = ChatAgent::builder(client)
        .tools(guarded.clone())
        .middleware(middleware.with_chat(StrictPairs))
        .save_each_call(store == "per_service_call");
    agent = if store == "file" {
        agent.provider(History::new(FileHistory::new(folder.path()).unwrap()))
    } else {
        agent.provider(History::new(SessionHistory::new()))
    };
    if store == "compaction" {
        agent = agent.compaction(Compaction::new(SlidingWindowStrategy::new(2).unwrap()));
    }
    let agent = agent.build().unwrap();
    let session = Session::new();
    let paused = play(agent.run("go").session(&session), is_streamed).await;
    let mut approval = approvals(&paused.unwrap(), true);
    let note = Content::text("note");
    let resume = match layout {
        "one_message" => {
            approval.push(note);
            vec![user(approval)]
        }
        "response_then_text" => vec![user(approval), user(vec![note])],
        _ => vec![user(vec![note]), user(approval)],
    };
    goes_on(&agent, &session, resume, 3, is_streamed).await;
    assert_eq!(guarded.call_count(), 1);
    if store != "compaction" {
        let sent = describe(requests.all()[1].messages.visible());
        let start = [
            "user:text:go",
            "assistant:function_call:c1",
            "tool:function_result:c1",
        ];
        assert_eq!(sent[..3], start, "{store} {layout}");
    }
}

#[tokio::test]
async fn test_mixed_batch_resume_with_text_leaves_a_session_that_accepts_later_turns() {
    for (is_streamed, is_text_first) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let local = tool("local_tool", &[], |_| "local result".to_owned());
        let host = Tool::declaration("host_tool", "", json!({"type": "object"}));
        let requests = Requests::new();
        let batch = vec![call("h1", "host_tool"), call("l1", "local_tool")];
        let texts = ["done", "again 1", "again 2"].map(say);
        let client = FakeClient::new([answer(batch)].into_iter().chain(texts));
        let middleware = MiddlewareSet::new().with_chat(requests.clone());
        let agent = ChatAgent::builder(client)
            .tools([local.clone(), host])
            .provider(History::new(SessionHistory::new()))
            .middleware(middleware.with_chat(StrictPairs));
        let agent = agent.build().unwrap();
        let session = Session::new();
        let paused = play(agent.run("go").session(&session), is_streamed).await;
        let paused = paused.unwrap();
        let waiting = contents(&paused.messages).into_iter();
        let waiting = waiting.filter(|one| one.user_input_request);
        let results: Vec<_> = waiting
            .filter_map(|call| answer_to(call, "host result"))
            .collect();
        assert_eq!(results.len(), 1);
        let mut resume = vec![Message::tool(results), Message::user("note")];
        if is_text_first {
            resume.reverse();
        }
        goes_on(&agent, &session, resume, 2, is_streamed).await;
        assert_eq!(local.call_count(), 1);
        let start = [
            "user:text:go",
            "assistant:function_call:h1",
            "assistant:function_call:l1",
            "tool:function_result:h1",
            "tool:function_result:l1",
        ];
        assert_eq!(describe(requests.all()[1].messages.visible())[..5], start);
    }
}
