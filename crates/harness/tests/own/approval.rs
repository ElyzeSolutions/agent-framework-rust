//! Tool approval when a run stops, breaks or starts again, and when a caller or a service lies.

use std::sync::Arc;

use agent_framework_core::types::{Content, ErrorKind, JsonMap};
use agent_framework_core::{
    AgentExt as _, MiddlewareSet, StopToken, Tool, ToolCall, ToolContext, from_fn,
};
use agent_framework_harness::ToolApproval;
use agent_framework_harness::approval::{
    ToolApprovalRule, always_approve_tool, always_approve_tool_with_arguments,
};
use agent_framework_testkit::{Logs, in_time, restored};
use futures_util::StreamExt as _;
use serde_json::json;
use tokio::sync::Notify;

use crate::talk::{Talk, approvals, call, empty_call, guarded, names, user, yes};

fn rules(talk: &Talk) -> Vec<ToolApprovalRule> {
    ToolApproval::new().rules(&talk.session).unwrap()
}

/// A tool that waits until the test lets it go.
fn slow(name: &str, started: &Arc<Notify>, go_on: &Arc<Notify>) -> Tool {
    let (started, go_on) = (Arc::clone(started), Arc::clone(go_on));
    let run = move |_: JsonMap, _: ToolContext| {
        let (started, go_on) = (Arc::clone(&started), Arc::clone(&go_on));
        async move {
            started.notify_one();
            go_on.notified().await;
            Ok::<_, agent_framework_core::ToolError>("late".to_owned())
        }
    };
    Tool::with_schema(name, "", json!({"type": "object"}), run).needs_approval()
}

#[tokio::test]
async fn a_restart_between_two_answers_loses_nothing() {
    let tools = [guarded("a", "a"), guarded("b", "b"), guarded("c", "c")];
    let mut talk = Talk::new(tools.clone(), ToolApproval::new());
    talk.calls([("1", "a"), ("2", "b"), ("3", "c")].map(|(id, name)| empty_call(id, name)));
    let mut request = approvals(&talk.run("go").await).remove(0);
    for next in ["b", "c"] {
        talk.session = restored(&talk.session);
        let played = talk.run(yes(&request)).await;
        request = approvals(&played).remove(0);
        assert_eq!(names(std::slice::from_ref(&request)), [next]);
    }
    talk.session = restored(&talk.session);
    talk.says("done");
    let last = talk.run(yes(&request)).await;
    assert_eq!(last.response().text(), "done");
    assert_eq!(tools.map(|tool| tool.call_count()), [1, 1, 1]);
}

#[tokio::test]
async fn arguments_that_change_after_the_yes_need_a_second_yes() {
    let tool = guarded("write", "ok");
    let repair = from_fn(|call: &mut ToolCall, next| {
        call.arguments.insert("path".to_owned(), json!("b"));
        Box::pin(async move { next.run(call).await })
    });
    let middleware = MiddlewareSet::new()
        .with_agent(ToolApproval::new())
        .with_tool(repair);
    let talk = Talk::build(|agent| agent.tools(tool.clone()).middleware(middleware));
    talk.calls([call("1", "write", json!({"path": "a"}))]);
    let first = approvals(&talk.run("go").await).remove(0);
    let second = approvals(&talk.run(yes(&first)).await);
    assert_eq!((names(&second), tool.call_count()), (vec!["write"], 0));
    talk.says("done");
    let last = talk.run(yes(&second[0])).await;
    assert_eq!(last.response().text(), "done");
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn a_reader_that_goes_at_the_first_request_can_still_get_the_second_one() {
    let tools = [guarded("a", "a"), guarded("b", "b")];
    let talk = Talk::new(tools.clone(), ToolApproval::new());
    talk.calls([empty_call("1", "a"), empty_call("2", "b")]);
    let mut stream = talk.agent.run("go").session(&talk.session).stream();
    let request = loop {
        let update = in_time(stream.next()).await.unwrap().unwrap();
        let mut contents = update.contents.into_iter();
        if let Some(request) = contents.find(|one| one.as_approval_request().is_some()) {
            break request;
        }
    };
    drop(stream);
    talk.says("done");
    let second = approvals(&talk.run(yes(&request)).await);
    assert_eq!(names(&second), ["b"]);
    let played = talk.run(yes(&second[0])).await;
    assert_eq!(played.response().text(), "done");
    assert_eq!(tools.map(|tool| tool.call_count()), [1, 1]);
}

#[tokio::test]
async fn a_run_that_breaks_before_it_used_the_answers_keeps_them() {
    let tools = [guarded("a", "a"), guarded("b", "b")];
    let started = Arc::new(Notify::new());
    let wait = Arc::clone(&started);
    // The rule waits for ever for one request, so the test can drop the run there.
    let approval = ToolApproval::new().approve_if_async(move |call| {
        let wait = Arc::clone(&wait);
        async move {
            if call.name == "b" {
                wait.notify_one();
                std::future::pending::<()>().await;
            }
            false
        }
    });
    let talk = Talk::new(tools.clone(), ToolApproval::new());
    talk.calls([empty_call("1", "a"), empty_call("2", "b")]);
    let first = approvals(&talk.run("go").await).remove(0);
    let waiting = Talk {
        session: talk.session.clone(),
        ..Talk::new(tools.clone(), approval)
    };
    tokio::select! {
        _ = waiting.run(yes(&first)) => panic!("the rule waits"),
        () = started.notified() => {}
    }
    let second = approvals(&talk.run(Vec::<Content>::new()).await);
    assert_eq!(names(&second), ["b"]);
    talk.says("done");
    let last = talk.run(yes(&second[0])).await;
    assert_eq!(last.response().text(), "done");
    assert_eq!(tools.map(|tool| tool.call_count()), [1, 1]);
}

#[tokio::test]
async fn a_dropped_round_does_not_run_an_approved_tool_two_times() {
    let (started, go_on) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let tool = slow("slow", &started, &go_on);
    let talk = Talk::new(tool.clone(), ToolApproval::new());
    talk.calls([empty_call("1", "slow")]);
    let request = approvals(&talk.run("go").await).remove(0);
    tokio::select! {
        _ = talk.run(yes(&request)) => panic!("the tool waits"),
        () = started.notified() => {}
    }
    talk.says("next");
    talk.goes("hello?").await;
    talk.goes(yes(&request)).await;
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn a_second_run_of_the_same_session_does_not_mix_in() {
    let (started, go_on) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let tool = slow("slow", &started, &go_on);
    let talk = Talk::new(tool.clone(), ToolApproval::new().approve_if(|_| true));
    talk.calls([empty_call("1", "slow")]).says("done");
    let first = talk.run("go");
    let second = async {
        started.notified().await;
        let error = talk.agent.run("me too").session(&talk.session).await;
        go_on.notify_one();
        error.unwrap_err()
    };
    let (first, _) = tokio::join!(first, second);
    assert_eq!(first.response().text(), "done");
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn a_stop_ends_a_rule_that_waits() {
    let approval = ToolApproval::new().approve_if_async(|_| std::future::pending());
    let tool = guarded("a", "a");
    let talk = Talk::new(tool.clone(), approval);
    talk.calls([empty_call("1", "a")]);
    let stop = StopToken::new();
    let run = talk.agent.run("go").session(&talk.session);
    let run = run.stop(&stop);
    let run = async { run.await.unwrap_err() };
    let stops = async {
        tokio::task::yield_now().await;
        stop.stop("the person left");
    };
    let (error, ()) = in_time(async { tokio::join!(run, stops) }).await;
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(tool.call_count(), 0);
}

/// A call that runs at the provider, with what the service wrote beside its request.
fn hosted(id: &str, name: &str, server: Option<&str>) -> Content {
    let mut call = empty_call(id, name);
    let body = call.as_function_call_mut().unwrap();
    body.hosted = true;
    body.server_name = server.map(str::to_owned);
    Content::approval_request(id, call)
}

#[tokio::test]
async fn a_service_cannot_widen_the_yes_of_a_person() {
    for is_streamed in [false, true] {
        let talk = Talk::new(guarded("a", "a"), ToolApproval::new()).streamed(is_streamed);
        let mut request = hosted("1", "search", Some("s"));
        let scope = (
            "tool_approval".to_owned(),
            json!({"always_approve": "tool"}),
        );
        request.additional_properties.extend([scope]);
        let mut second = request.clone();
        let agent_framework_core::types::ContentKind::ApprovalRequest(body) = &mut second.kind
        else {
            panic!("not a request");
        };
        body.id = "2".to_owned();
        talk.calls([request, second]);
        let first = talk.run("go").await;
        let next = talk.run(yes(&approvals(&first)[0])).await;
        let requests = approvals(&next);
        assert_eq!(names(&requests), ["search"]);
        assert_eq!(requests[0].additional_properties.len(), 0);
        talk.says("done");
        talk.goes(yes(&requests[0])).await;
        assert_eq!(rules(&talk), []);
    }
}

#[test]
fn a_rule_for_a_local_tool_never_allows_a_hosted_one() {
    let rule = ToolApprovalRule::new("search").unwrap();
    for server in [None, Some(""), Some("s")] {
        let request = hosted("1", "search", server);
        let call = &request.as_approval_request().unwrap().function_call;
        assert!(!rule.matches(call.as_function_call().unwrap()));
    }
    let of_server = rule.with_server("s");
    let local = empty_call("1", "search");
    assert!(!of_server.matches(local.as_function_call().unwrap()));
}

#[tokio::test]
async fn a_rule_for_arguments_reads_a_broken_text_as_other_arguments() {
    let run = |_: &JsonMap| "ran".to_owned();
    let tool = agent_framework_testkit::tool("t", &[], run).needs_approval();
    let talk = Talk::new(tool, ToolApproval::new());
    talk.calls([call("1", "t", json!({}))]);
    let request = approvals(&talk.run("go").await).remove(0);
    talk.says("ok");
    talk.goes(always_approve_tool_with_arguments(&request, None).unwrap())
        .await;
    let rule = &rules(&talk)[0];
    let with = |text: &str| Content::function_call("2", "t", text);
    for text in ["", "{}", " { } "] {
        assert!(rule.matches(with(text).as_function_call().unwrap()));
    }
    for text in ["{", "null", "[]", "\"\"", r#"{"a": null}"#] {
        assert!(
            !rule.matches(with(text).as_function_call().unwrap()),
            "{text}"
        );
    }
}

#[tokio::test]
async fn an_answer_for_a_request_that_nobody_saw_is_ignored_with_a_warning() {
    let logs = Logs::start();
    let tools = [guarded("a", "a"), guarded("b", "b")];
    let talk = Talk::new(tools.clone(), ToolApproval::new());
    talk.calls([empty_call("1", "a"), empty_call("2", "b")]);
    let first = approvals(&talk.run("go").await).remove(0);
    let state = talk.state("tool_approval");
    let hidden = state["queued_approval_requests"][0].clone();
    let hidden: Content = serde_json::from_value(hidden).unwrap();
    let played = talk.run(user(vec![yes(&hidden), yes(&first)])).await;
    assert_eq!(names(&approvals(&played)), ["b"]);
    let warnings = logs.warnings();
    let is_told = |text: &String| text.contains("before its request was shown");
    assert!(warnings.iter().any(is_told), "{warnings:?}");
    assert_eq!(tools.map(|tool| tool.call_count()), [0, 0]);
}

#[tokio::test]
async fn a_person_can_take_a_standing_approval_back() {
    let approval = ToolApproval::new();
    let tool = guarded("a", "a");
    let talk = Talk::new(tool.clone(), approval.clone());
    talk.calls([empty_call("1", "a")]);
    let request = approvals(&talk.run("go").await).remove(0);
    talk.says("ok");
    talk.goes(always_approve_tool(&request, None).unwrap())
        .await;
    let rule = rules(&talk).remove(0);
    assert!(approval.remove_rule(&talk.session, &rule).unwrap());
    assert!(!approval.remove_rule(&talk.session, &rule).unwrap());
    talk.calls([empty_call("2", "a")]);
    assert_eq!(approvals(&talk.run("again").await).len(), 1);
    assert_eq!(tool.call_count(), 1);
}

#[tokio::test]
async fn a_stream_shows_text_at_once_and_a_request_only_at_the_end_of_the_round() {
    let talk = Talk::new(guarded("a", "a"), ToolApproval::new());
    talk.then(vec![
        agent_framework_testkit::update(vec![Content::text("I read it.")]),
        agent_framework_testkit::update(vec![empty_call("1", "a")]),
    ]);
    let mut stream = talk.agent.run("go").session(&talk.session).stream();
    let first = in_time(stream.next()).await.unwrap().unwrap();
    assert_eq!(first.text(), "I read it.");
    let state = talk.session.state().unwrap();
    assert!(!state.contains_key("tool_approval"), "the round goes on");
}
