//! A server that goes on with the work of a lost one.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::AgentResponse;
use agent_framework_core::{ChatOptions, Session};
use agent_framework_foundry_hosting::ParsedAgentRequest;
use agent_framework_foundry_hosting_responses::ResponsesHost;
use agent_framework_testkit::Act;
use serde_json::{Value, json};

use super::{
    ID, TOKEN, WORK, Work, assert_done, assert_failed, keep_thread, later, reason, start, texts,
};
use crate::support::Caller;
use crate::support::crash::crash;

const PARENT: &str = "caresp_0123456789abcdef00parnt0parnt0parnt0parnt0parnt012";

/// Loses a server with this host at the first moment when `is_time` is true.
async fn lose(work: &Work, host: ResponsesHost, more: Value, is_time: fn(&Work) -> bool) {
    let seen = work.clone();
    let work = move || async move {
        let caller = Caller::local(host).with_header("x-agent-response-id", ID);
        start(&caller, more).await;
    };
    crash(work, move || is_time(&seen)).await;
}

#[tokio::test(start_paused = true)]
async fn test_provider_recovery_without_saved_token_does_not_restart_job() {
    let work = Work::new(later(texts("done")));
    work.sessions.hold(true);
    lose(&work, work.host(), json!({}), |work| {
        !work.sessions.saved().is_empty()
    })
    .await;
    work.sessions.hold(false);
    let answer = work.caller().until_done(ID).await;
    assert_failed(&answer, "before its continuation token was stored");
    assert_eq!(work.agent.requests().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn test_provider_recovery_polls_saved_token_without_reclaiming_parent() {
    let work = Work::new(later(texts("resumed")));
    let parent = Session::new();
    parent.set_service_id(Some(json!("previous-service-session")));
    work.sessions.put(PARENT, &parent);
    let more = json!({"previous_response_id": PARENT});
    lose(&work, work.host(), more, Work::has_token).await;
    let child = |work: &Work| work.sessions.state(PARENT, "_foundry_service_child");
    assert_eq!(child(&work), Some(json!(ID)));
    let token = &work.state().unwrap()["continuation_token"];
    assert_eq!(token, &json!({"response_id": TOKEN}));
    let answer = work.caller().until_done(ID).await;
    assert_done(&answer);
    assert!(answer["output"].to_string().contains("resumed"));
    assert!(!answer.to_string().contains(TOKEN));
    let requests = work.agent.requests();
    assert_eq!(requests.len(), 2);
    assert!(
        requests
            .iter()
            .all(|it| it.options.extra["background"] == true)
    );
    assert_eq!(child(&work), Some(json!(ID)));
    let saved = work.sessions.get(ID).unwrap();
    assert_eq!(saved.service_id(), Some(json!(super::THREAD)));
    assert_eq!(work.state().unwrap()["completed"], true);
}

#[tokio::test(start_paused = true)]
async fn test_provider_recovery_calls_the_parser_again_and_uses_only_its_options() {
    let work = Work::new(later(texts("resumed")));
    let seen: Arc<Mutex<Vec<bool>>> = Arc::default();
    let host = || {
        let seen = Arc::clone(&seen);
        work.host().parse_input(move |request| {
            seen.lock().unwrap().push(request.is_recovery);
            async {
                let mut options = crate::support::models::extra("background", true);
                options.temperature = Some(0.3);
                let options: ChatOptions = options;
                Ok(ParsedAgentRequest::new("long job").with_options(options))
            }
        })
    };
    lose(&work, host(), json!({}), Work::has_token).await;
    assert_done(&Caller::local(host()).until_done(ID).await);
    assert_eq!(*seen.lock().unwrap(), [false, true]);
    assert_eq!(work.agent.inputs(), [vec!["long job".to_owned()], vec![]]);
    let options = &work.agent.requests()[1].options;
    assert_eq!(options.temperature, Some(0.3));
    let token = options.continuation_token.clone().unwrap();
    assert_eq!(token.0, super::token());
}

fn has_all(work: &Work) -> bool {
    work.state().is_some_and(|state| state["completed"] == true)
}

/// The service gives its last answer one time. When the server is lost after that, the answer comes from the session.
#[tokio::test(start_paused = true)]
async fn test_final_provider_poll_keeps_token_for_crash_recovery() {
    let work = Work::new(later(texts("finished")));
    work.sessions
        .hang_after(|_, session| session["state"][WORK]["completed"] == true);
    lose(&work, work.host(), json!({}), has_all).await;
    let state = work.state().unwrap();
    assert_eq!(state["outer_response_id"], ID);
    assert_eq!(state["continuation_token"], json!({"response_id": TOKEN}));
    assert_eq!(state["outputs"].as_array().unwrap().len(), 1);
    let answer = work.caller().until_done(ID).await;
    assert_done(&answer);
    assert!(!answer.to_string().contains(TOKEN));
    let requests = work.agent.requests();
    assert!(
        requests
            .iter()
            .all(|it| it.options.extra["background"] == true)
    );
    for request in &requests[1..] {
        let token = request.options.continuation_token.clone().unwrap();
        assert_eq!(token.0, super::token());
    }
}

#[tokio::test(start_paused = true)]
async fn test_provider_recovery_keeps_checkpointed_output_once() {
    let cases = [
        ("stop", None),
        ("length", Some("max_output_tokens")),
        ("content_filter", Some("content_filter")),
    ];
    for (name, incomplete) in cases {
        for count in [15, 16] {
            let mut last: AgentResponse = texts("done");
            let counts =
                json!({"input_token_count": 3, "output_token_count": 2, "total_token_count": 5});
            last.usage_details = Some(serde_json::from_value(counts).unwrap());
            last.finish_reason = Some(reason(name));
            let work = Work::new(later(last));
            let notes: serde_json::Map<String, Value> = (0..count)
                .map(|index| (format!("key-{index}"), json!(format!("value-{index}"))))
                .collect();
            let more = json!({"metadata": notes});
            // The answer is lost two times, each time after the service gave all of it.
            work.sessions
                .hang_after(|_, session| session["state"][WORK]["completed"] == true);
            lose(&work, work.host(), more, has_all).await;
            let (seen, host) = (work.clone(), work.host());
            let again = move || async move {
                Caller::local(host).get(&format!("/responses/{ID}")).await;
            };
            let before = work.sessions.loads().len();
            crash(again, move || seen.sessions.loads().len() > before).await;
            let answer = work.caller().until_done(ID).await;
            match incomplete {
                None => assert_done(&answer),
                Some(reason) => {
                    assert_eq!(answer["incomplete_details"], json!({"reason": reason}));
                }
            }
            let output = answer["output"].as_array().unwrap();
            assert_eq!(output.len(), 1);
            let parts = output[0]["content"].as_array().unwrap();
            assert_eq!(parts.len(), 1);
            assert_eq!(parts[0]["text"], "done");
            assert_eq!(answer["usage"]["total_tokens"], 5);
            assert_eq!(answer["metadata"], json!(notes));
            assert!(answer.get("internal_metadata").is_none());
            assert!(!answer.to_string().contains(TOKEN));
            assert_eq!(work.agent.requests().len(), 2);
        }
    }
}

/// Without `recover_background` a lost answer says that it failed, and the work does not start again.
#[tokio::test(start_paused = true)]
async fn an_answer_without_recovery_fails_after_a_restart() {
    let work = Work::new(Act::decide(|request| {
        keep_thread(request);
        Act::Wait(vec![])
    }));
    let host = || {
        crate::support::host(&work.agent)
            .history(agent_framework_foundry_hosting_responses::HistorySource::Agent)
            .sessions(Arc::new(work.sessions.clone()))
            .responses(Arc::clone(&work.store))
    };
    lose(&work, host(), json!({}), |work| work.agent.open_runs() == 1).await;
    let answer = Caller::local(host()).until_done(ID).await;
    assert_failed(&answer, "An internal server error occurred.");
    assert_eq!(work.agent.requests().len(), 1);
    assert_eq!(work.sessions.state(ID, WORK), None);
}
