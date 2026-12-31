//! A fresh context: the session goes back to what it was before the loop.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, JsonMap, Role};
use agent_framework_core::{
    AgentContext, AgentStream, ClientInfo, MiddlewareSet, Session, from_fn, keys,
};
use agent_framework_harness::looping::AgentLoop;
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use super::{Seen, always, asked, goes, has, looping};
use crate::talk::Talk;

/// Two rounds in a fresh context. `work` stands in for the agent and changes the session. The result is what the session had when each
/// round began.
async fn sessions(
    session: &Session,
    work: impl Fn(&Session) + Send + Sync + 'static,
) -> Vec<(Option<Value>, JsonMap)> {
    let seen = Seen::default();
    let (sees, work) = (seen.clone(), Arc::new(work));
    let agent = from_fn(move |context: &mut AgentContext, _| {
        let (sees, work) = (sees.clone(), Arc::clone(&work));
        Box::pin(async move {
            let session = context.request.session.as_ref().unwrap();
            sees.add((session.service_id(), session.state().unwrap()));
            work(session);
            context.reply = Some(AgentStream::from_response(AgentResponse::default()));
            Ok(())
        })
    });
    let agent_loop = AgentLoop::new(always).max_rounds(2).fresh_context();
    let middleware = MiddlewareSet::new()
        .with_agent(agent_loop)
        .with_agent(agent);
    let mut talk = Talk::build(|agent| agent.middleware(middleware));
    talk.session = session.clone();
    talk.goes("go").await;
    seen.all()
}

#[tokio::test]
async fn test_fresh_context_restore_preserves_live_function_settlement_state() {
    let session = Session::new();
    session.set(keys::SETTLEMENT, json!({"runs": ["committed"]}));
    let rounds = sessions(&session, |session| {
        session.remove(keys::SETTLEMENT);
    });
    let rounds = rounds.await;
    assert!(rounds[0].1.contains_key(keys::SETTLEMENT));
    assert!(!rounds[1].1.contains_key(keys::SETTLEMENT));

    let session = Session::new();
    let pending = json!({"runs": ["pending"]});
    let new = pending.clone();
    let rounds = sessions(&session, move |session| {
        session.set(keys::SETTLEMENT, new.clone());
    });
    let rounds = rounds.await;
    assert!(!rounds[0].1.contains_key(keys::SETTLEMENT));
    assert_eq!(rounds[1].1[keys::SETTLEMENT], pending);
}

#[tokio::test]
async fn test_restore_session_resets_to_snapshot() {
    let session = Session::new();
    session.set_service_id(Some(json!("svc-baseline")));
    session.set("k", json!("baseline"));
    let rounds = sessions(&session, |session| {
        session.set_service_id(Some(json!("svc-mutated")));
        session.set("k", json!("mutated"));
        session.set("added", json!("in-loop"));
    });
    let before = json!({"k": "baseline"});
    let before: JsonMap = serde_json::from_value(before).unwrap();
    let before = (Some(json!("svc-baseline")), before);
    assert_eq!(rounds.await, [before.clone(), before]);
}

#[tokio::test]
async fn test_fresh_context_resets_to_original_task_plus_progress() {
    let agent_loop = AgentLoop::new(always)
        .max_rounds(2)
        .fresh_context()
        .progress(|round| Some(format!("note-{}", round.number)));
    let talk = looping(agent_loop, &[]);
    goes(&talk, "original task").await;
    let second = asked(&talk.client, 1);
    assert_eq!(second[0], "original task");
    assert!(has(&second, "note-1"));
}

#[tokio::test]
async fn test_fresh_context_with_session_resets_history() {
    let agent_loop = AgentLoop::new(always)
        .max_rounds(2)
        .fresh_context()
        .hide_progress();
    let talk = looping(agent_loop, &["alpha", "beta"]);
    talk.goes("task").await;
    let second = asked(&talk.client, 1);
    assert!(!has(&second, "alpha"), "{second:?}");
    assert_eq!(second[0], "task");
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is an axis of the matrix"
)]
struct Case {
    is_streamed: bool,
    is_fresh: bool,
    shows_progress: bool,
    service_stores: bool,
}

/// An agent for two runs of two rounds.
fn talk_of(case: &Case) -> Talk {
    let mut agent_loop = AgentLoop::new(always)
        .max_rounds(2)
        .progress(|round| Some(format!("note-{}", round.number)));
    if case.is_fresh {
        agent_loop = agent_loop.fresh_context();
    }
    if !case.shows_progress {
        agent_loop = agent_loop.hide_progress();
    }
    let answers = ["r1i1", "r1i2", "r2i1", "r2i2"].into_iter().zip(1..);
    let answers = answers.map(|(text, number)| {
        let mut answer = say(text);
        answer.conversation_id = case.service_stores.then(|| format!("conv-{number}"));
        answer
    });
    let client = FakeClient::new(answers).with_info(ClientInfo {
        stores_by_default: case.service_stores,
        ..ClientInfo::default()
    });
    let middleware = MiddlewareSet::new().with_agent(agent_loop);
    let agent = agent_framework_agent::ChatAgent::builder(client.clone()).middleware(middleware);
    Talk {
        client,
        agent: agent.build().unwrap(),
        session: Session::new(),
        is_streamed: case.is_streamed,
    }
}

/// After a run, the session has the last round, so the next run goes on from there in each case.
#[tokio::test]
async fn test_fresh_context_session_matrix() {
    for number in 0..16 {
        let [is_streamed, is_fresh, shows_progress, service_stores] =
            [1, 2, 4, 8].map(|bit| number & bit != 0);
        let case = Case {
            is_streamed,
            is_fresh,
            shows_progress,
            service_stores,
        };
        let talk = talk_of(&case);
        let kept = || serde_json::to_string(&talk.session.state().unwrap()).unwrap();
        talk.goes("task-1").await;
        let (first, first_id) = (kept(), talk.session.service_id());
        talk.goes("task-2").await;
        let (second, second_id) = (kept(), talk.session.service_id());
        assert_eq!(talk.client.calls(), 4);
        let request = |number| asked(&talk.client, number);
        for later in [1, 3] {
            assert_eq!(has(&request(later), "Progress so far"), shows_progress);
        }
        assert_eq!(has(&request(1), "note-1"), shows_progress);
        if service_stores {
            let ids = talk.client.requests();
            let ids = ids
                .iter()
                .map(|request| request.options.conversation_id.as_deref());
            let expected = if is_fresh {
                [None, None, Some("conv-2"), Some("conv-2")]
            } else {
                [None, Some("conv-1"), Some("conv-2"), Some("conv-3")]
            };
            assert_eq!(ids.collect::<Vec<_>>(), expected, "case {number}");
            assert_eq!(first_id, Some(json!("conv-2")));
            assert_eq!(second_id, Some(json!("conv-4")));
        } else {
            assert!(has(&request(2), "r1i2"));
            assert!(first.contains("r1i2"));
            assert!(second.contains("r1i2"));
            assert_eq!(has(&request(1), "r1i1"), !is_fresh, "case {number}");
            assert_eq!(has(&request(3), "r2i1"), !is_fresh, "case {number}");
            assert_eq!(first.contains("r1i1"), !is_fresh, "case {number}");
        }
        let roles = talk.last_request();
        assert_eq!(roles.last().unwrap().role, Role::USER);
    }
}
