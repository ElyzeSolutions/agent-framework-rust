//! Which turn goes on from which state.

use std::sync::{Arc, Mutex};

use agent_framework_foundry_hosting::{InvalidHostedRequest, StoreErrorKind};
use agent_framework_workflows::{Workflow, WorkflowBuilder};
use serde_json::{Value, json};

use crate::support::flows::{
    FlowCaller, Flows, Notes, approvals, counter, flow, texts, ticket_turn,
};
use crate::support::{Caller, Reply, read};

fn ticket(text: &str, increment: i64) -> String {
    json!({"text": text, "increment": increment}).to_string()
}

fn value(reply: &Reply) -> Value {
    let output = reply.output();
    assert_eq!(output[0]["type"], "structured_outputs");
    output[0]["output"].clone()
}

#[tokio::test]
async fn test_typed_native_turns_use_fresh_graphs_and_exact_state() {
    let scopes: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let seen = Arc::clone(&scopes);
    let flows = Flows::made_by(move |request| {
        let call = request
            .context
            .call_id
            .as_ref()
            .unwrap()
            .as_str()
            .to_owned();
        let place = request.scope.storage_key();
        seen.lock().unwrap().push((place, call));
        let workflow = flow(&counter(&Notes::default()));
        Box::pin(std::future::ready(Ok(workflow)))
    });
    let flows = flows.parse(ticket_turn);
    let caller = flows.caller();
    let first = caller.say(ticket("one", 2)).await;
    assert_eq!(value(&first), json!({"text": "one", "count": 2}));

    let other = FlowCaller(caller.0.with_header("x-agent-foundry-call-id", "call-two"));
    let second = other.follow(ticket("two", 3), &first).await;
    assert_eq!(value(&second), json!({"text": "two", "count": 5}));
    {
        let scopes = scopes.lock().unwrap();
        assert_eq!(scopes[0].0, scopes[1].0);
        assert_ne!(scopes[0].1, scopes[1].1);
    }
    let third = flows.caller().follow(ticket("three", 1), &second).await;
    assert_eq!(value(&third)["count"], 6);
    let stale = caller.follow(ticket("fork", 1), &first).await;
    stale.assert_wrong("stale or forked");

    let records = flows.states.find("response-").await;
    let checkpoint = |id: String| {
        let own = records
            .iter()
            .find(|it| it["binding"]["response_id"] == *id);
        own.unwrap()["binding"]["checkpoint_id"].clone()
    };
    assert_ne!(checkpoint(first.id()), checkpoint(third.id()));
    assert!(!first.body.contains("internal_metadata"));
}

#[tokio::test]
async fn test_native_continuation_rejects_cross_scope() {
    let caller = Flows::counting().caller();
    let first = caller.say(ticket("one", 1)).await;
    let id = first.id();
    let foreign = [
        (
            caller.clone(),
            json!({"previous_response_id": id, "agent_session_id": "other"}),
        ),
        (caller.as_user("other"), json!({"previous_response_id": id})),
    ];
    for (caller, more) in foreign {
        let second = caller.send(ticket("two", 1), more).await;
        assert_eq!(second.answer()["status"], "failed");
        assert_eq!(second.answer()["output"], json!([]));
    }
}

#[tokio::test]
async fn test_reclaim_setting_selects_which_earlier_turns_keep_their_workflow_state() {
    for reclaim in [false, true] {
        let flows = Flows::counting().with(move |host| host.delete_old(reclaim));
        let caller = flows.caller();
        let mut replies: Vec<Reply> = Vec::new();
        for number in 1..5 {
            let text = ticket("turn", 1);
            let reply = match replies.last() {
                Some(last) => caller.follow(text, last).await,
                None => caller.say(text).await,
            };
            assert_eq!(value(&reply)["count"], number);
            replies.push(reply);
        }
        let mut kept = Vec::new();
        for reply in &replies {
            kept.push(flows.states.status(&reply.id()).await.is_some());
        }
        assert_eq!(kept, [!reclaim, !reclaim, true, true]);
        let stale = caller.follow(ticket("fork", 1), &replies[0]).await;
        stale.assert_wrong(if reclaim {
            "no completed workflow checkpoint"
        } else {
            "stale or forked"
        });
        assert_eq!(caller.stored(&replies[0].id()).await["status"], "completed");
        let latest = caller.follow(ticket("next", 1), &replies[3]).await;
        assert_eq!(value(&latest)["count"], 5);
    }
}

#[tokio::test]
async fn test_graph_change_cannot_choose_a_new_unrelated_checkpoint() {
    let flows = Flows::counting();
    let first = flows.caller().say(ticket("one", 1)).await;
    let changed = Flows::new(|| {
        let start = counter(&Notes::default());
        WorkflowBuilder::new(&start)
            .name("changed")
            .build()
            .unwrap()
    });
    let changed = flows.becomes(&changed.parse(ticket_turn));
    let second = changed.caller().follow(ticket("two", 1), &first).await;
    second.assert_failed("graph");
}

#[tokio::test]
async fn test_caller_visible_failure_code_requires_persisted_abort() {
    for stream in [false, true] {
        let flows = Flows::counting();
        let refuses = flows.clone().parse(|_| {
            let text = "prompt must be a string";
            Err(InvalidHostedRequest::new(text).into())
        });
        let more = json!({"stream": stream});
        let refused = refuses.caller().send("one", more.clone()).await;
        refused.assert_failure("invalid_prompt", "prompt must be a string");
        // Another request is faster. The end of this turn can be saved, or not.
        for abort_fails in [false, true] {
            let flows = Flows::counting();
            flows.states.fail_put(move |key, value| {
                if key.starts_with("response-") {
                    return Some(StoreErrorKind::Changed);
                }
                (abort_fails && value["blocked"] == true).then_some(StoreErrorKind::Unavailable)
            });
            let lost = flows.caller().send(ticket("one", 1), more.clone()).await;
            let (code, _) = lost.failure();
            let expected = if abort_fails {
                "server_error"
            } else {
                "conversation_locked"
            };
            assert_eq!(code, expected);
            assert!(!lost.body.contains("the store has a secret"));
        }
    }
}

#[tokio::test]
async fn test_caller_mistake_in_a_continuation_is_invalid_prompt_with_its_reason() {
    const UNKNOWN: &str =
        "The previous response has no completed workflow checkpoint in this trusted scope.";
    for stream in [false, true] {
        let caller = Flows::new(|| flow(&approvals())).caller();
        let first = caller.say("/safe").await;
        let id = first.id();
        let next = |more: Value| {
            let mut all = json!({"previous_response_id": id, "stream": stream});
            let more = more.as_object().unwrap().clone();
            all.as_object_mut().unwrap().extend(more);
            all
        };
        let waits = "This workflow is awaiting replies; do not replace them with new input.";
        let stateless =
            "store=false workflow requests cannot continue stored state; start a one-shot turn.";
        let cases = [
            (json!({}), waits),
            (json!({"store": false}), stateless),
            (json!({"agent_session_id": "other"}), UNKNOWN),
            (
                json!({"previous_response_id": format!("caresp_{}", "0".repeat(50))}),
                UNKNOWN,
            ),
        ];
        for (more, text) in cases {
            caller
                .send("new input", next(more))
                .await
                .assert_wrong(text);
        }
        let other = caller.as_user("other");
        other
            .send("new input", next(json!({})))
            .await
            .assert_wrong(UNKNOWN);
    }
}

#[tokio::test]
async fn test_store_false_has_no_durable_native_state_and_cannot_pause() {
    let flows = Flows::counting();
    let more = json!({"store": false});
    let reply = flows.caller().send(ticket("one", 1), more.clone()).await;
    assert_eq!(value(&reply)["count"], 1);
    let asks = flows.becomes(&Flows::new(|| flow(&approvals())));
    let paused = asks.caller().send("/safe", more).await;
    paused.assert_wrong("requires store=true");
    assert_eq!(paused.answer()["output"], json!([]));
    assert_eq!(flows.states.seen(), Vec::<String>::new());
}

#[tokio::test]
async fn test_concurrent_continuations_of_one_response_dispatch_only_one_workflow_turn() {
    let notes = Notes::default();
    let seen = notes.clone();
    let flows = Flows::new(move || flow(&counter(&seen))).parse(ticket_turn);
    let caller = flows.caller();
    let first = caller.say(ticket("one", 1)).await;
    let (left, right) = tokio::join!(
        caller.follow(ticket("left", 1), &first),
        caller.follow(ticket("right", 1), &first),
    );
    let mut ends = [left, right].map(|it| it.answer()["status"].as_str().unwrap().to_owned());
    ends.sort();
    assert_eq!(ends, ["completed", "failed"]);
    let notes = notes.all();
    assert_eq!((notes.len(), notes[0].as_str()), (2, "one"));
}

#[tokio::test]
async fn test_unsupported_shared_workflow_is_not_cloned_or_unwrapped() {
    let shared = flow(&counter(&Notes::default()));
    assert_one_use(move || shared.clone()).await;
}

#[tokio::test]
async fn test_new_workflow_wrapper_does_not_hide_shared_builder_executors() {
    let start = counter(&Notes::default());
    assert_one_use(move || flow(&start)).await;
}

/// The second request must not get the executors of the first one.
async fn assert_one_use(make: impl Fn() -> Workflow + Send + Sync + 'static) {
    let caller = Flows::new(make).parse(ticket_turn).caller();
    let more = json!({"store": false});
    let first = caller.send(ticket("one", 1), more.clone()).await;
    assert_eq!(value(&first)["count"], 1);
    let second = caller.send(ticket("two", 1), more).await;
    second.assert_failed("Native workflow preparation failed.");
    assert_eq!(second.answer()["output"], json!([]));
}

#[tokio::test]
async fn test_workflow_host_prefix_preserves_create_and_retrieval_routes() {
    let flows = Flows::counting().with(|host| host.prefix("api/v1"));
    let caller = Caller::local(flows.host());
    for stream in [false, true] {
        let body = json!({"input": ticket("prefixed", 1), "stream": stream});
        let reply = caller.ask("POST", "/api/v1/responses", body.to_string());
        let reply = read(reply.await).await;
        assert_eq!(value(&reply), json!({"text": "prefixed", "count": 1}));
        let stored = caller
            .get(&format!("/api/v1/responses/{}", reply.id()))
            .await;
        assert_eq!(stored.output(), reply.output());
    }
}

#[tokio::test]
async fn test_parser_and_factory_receive_forwarded_client_headers() {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let (of_factory, of_parser) = (Arc::clone(&seen), Arc::clone(&seen));
    let flows = Flows::made_by(move |request| {
        let header = request.client_headers()["x-client-tenant"].clone();
        of_factory.lock().unwrap().push(format!("factory {header}"));
        Box::pin(std::future::ready(Ok(flow(&counter(&Notes::default())))))
    });
    let flows = flows.parse(move |request| {
        let header = &request.client_headers()["x-client-tenant"];
        of_parser.lock().unwrap().push(format!("parser {header}"));
        ticket_turn(request)
    });
    let caller = flows.caller().0.with_header("X-Client-Tenant", "contoso");
    let reply = FlowCaller(caller).say(ticket("one", 1)).await;
    assert!(texts(&reply.complete()).is_empty());
    assert_eq!(*seen.lock().unwrap(), ["factory contoso", "parser contoso"]);
}
