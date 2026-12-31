//! `core/tests/core/test_harness_tool_approval.py`: the tests with the security middleware.

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_core::{
    AgentExt as _, ChatContext, ChatRequest, MiddlewareSet, Session, Tool, from_fn,
};
use agent_framework_engine::pending_approval_ids;
use agent_framework_security::{Label, LabelTracker, PRINCIPALS, PolicyEnforcer};
use agent_framework_testkit::{FakeClient, answer, in_time, kinds, say};
use serde_json::{Value, json};

use crate::test_security::guard::{Guard, restricted};
use crate::test_security::secured::{Talk, calls_with, sent};
use crate::test_security::{Seen, label_for, person, source};

fn count(seen: &Seen) -> usize {
    seen.lock().unwrap().len()
}

/// The answer of a person.
fn yes(question: &Content) -> Message {
    Message::new(
        Role::USER,
        vec![question.to_approval_response(true).unwrap()],
    )
}

fn questions(answer: &AgentResponse) -> Vec<Content> {
    answer.user_input_requests().cloned().collect()
}

/// An agent with the middleware of a guard and without a provider.
fn manual(client: &FakeClient, guard: &Guard, tools: Vec<Tool>) -> ChatAgentBuilder {
    let middleware = MiddlewareSet {
        tool: guard.chain(),
        ..MiddlewareSet::default()
    };
    let agent = ChatAgent::builder(client.clone());
    agent.tools(tools).middleware(middleware)
}

/// The last request of the model has the call and its result one time, and no question.
fn is_clean(client: &FakeClient) {
    let request = client.requests().pop().unwrap();
    let kinds = kinds(request.messages.visible());
    let count = |kind: &str| kinds.iter().filter(|known| **known == kind).count();
    assert_eq!(count("function_call"), 1);
    assert_eq!(count("function_result"), 1);
    assert!(!kinds.iter().any(|kind| kind.contains("approval")));
}

fn has_result_and_text(answer: &AgentResponse) {
    assert_eq!(kinds(&answer.messages), ["function_result", "text"]);
}

#[tokio::test]
async fn test_manual_fides_no_session_does_not_make_approval_authoritative() {
    let (approved, seen) = source("approved_tool", json!({}), vec![Content::text("approved")]);
    let approved = approved.needs_approval();
    let (safe, safe_seen) = source("safe_tool", json!({}), vec![Content::text("safe")]);
    let calls = answer(vec![
        Content::function_call("approved-call", "approved_tool", "{}"),
        Content::function_call("safe-call", "safe_tool", "{}"),
    ]);
    let client = FakeClient::new([calls, say("done")]);
    let guard = Guard::hiding(PolicyEnforcer::new());
    let agent = manual(&client, &guard, vec![approved, safe])
        .build()
        .unwrap();
    let first = in_time(agent.run("request approval")).await.unwrap();
    let asked = questions(&first);
    let answers = asked
        .iter()
        .map(|one| one.to_approval_response(true).unwrap());
    let answers = Message::new(Role::USER, answers.collect());
    let resumed = in_time(agent.run(answers)).await.unwrap();
    assert_eq!((count(&seen), count(&safe_seen)), (0, 0));
    assert_eq!(kinds(&resumed.messages), ["text"]);
}

/// The first reference to a hidden content in a request.
fn reference_in(request: &ChatRequest) -> Option<String> {
    let text = sent(request);
    let start = text.find("var_")?;
    let is_part = |part: &char| part.is_ascii_alphanumeric() || *part == '_';
    Some(text[start..].chars().take_while(is_part).collect())
}

/// Contents that a run without a session hid are gone after it.
#[tokio::test]
async fn test_manual_fides_no_session_uses_isolated_run_scope() {
    let policy = json!({"source_integrity": "untrusted"});
    let payload = vec![Content::text("hidden payload")];
    let (origin, _) = source("untrusted_source", policy, payload);
    let policy = json!({"accepts_untrusted": true, "source_integrity": "trusted"});
    let (sink, seen) = source("forward_sink", policy, vec![Content::text("sent")]);
    let guard = Guard::hiding(PolicyEnforcer::new());
    let forward = |id: &str| {
        let arguments = json!({"value": format!("[{id}]")}).to_string();
        answer(vec![Content::function_call(
            "call-2",
            "forward_sink",
            arguments,
        )])
    };
    let call = Content::function_call("call-1", "untrusted_source", "{}");
    let client = FakeClient::new([answer(vec![call])]);
    // The model sends the content away as soon as it sees the reference.
    let model = client.clone();
    let sends = from_fn(move |call: &mut ChatContext, next| {
        if model.calls() == 1 {
            let id = reference_in(&call.request).unwrap();
            drop(model.clone().then(forward(&id)).then(say("first done")));
        }
        Box::pin(async move { next.run(call).await })
    });
    let agent = manual(&client, &guard, vec![origin, sink]);
    let agent = agent.middleware(MiddlewareSet::default().with_chat(sends));
    let agent = agent.build().unwrap();
    let first = in_time(agent.run("first run")).await.unwrap();
    assert_eq!(first.text(), "first done");

    let id = reference_in(&client.requests()[1]).unwrap();
    drop(client.clone().then(forward(&id)).then(say("second done")));
    let second = in_time(agent.run("second run")).await.unwrap();
    assert_eq!(second.text(), "second done");
    let sent: Vec<_> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|sent| sent["value"].clone())
        .collect();
    assert_eq!(sent, [json!("hidden payload"), json!(format!("[{id}]"))]);
    assert_eq!(guard.scope().variables().ids().unwrap().len(), 0);
}

#[tokio::test]
async fn test_policy_approval_resume_supports_enum_arguments() {
    for (values, value) in [(json!(["alpha"]), json!("alpha")), (json!([1]), json!(1))] {
        for is_streamed in [false, true] {
            let (tool, seen) = restricted(json!({}));
            let tool = tool.change(|spec| {
                spec.parameters = json!({
                    "type": "object",
                    "properties": {"value": {"enum": values}},
                    "required": ["value"],
                })
                .into();
            });
            let client = calls_with(tool.name(), json!({"value": value}));
            let talk = Talk::asking(client).tool(&tool).streamed(is_streamed);
            let scope = talk.secure.scope(&talk.session);
            scope.restrict(&Label::untrusted()).unwrap();
            let asked = questions(&talk.say("run enum").await);
            assert_eq!(count(&seen), 0);
            let resumed = talk.say(yes(&asked[0])).await;
            has_result_and_text(&resumed);
            assert_eq!(seen.lock().unwrap()[0]["value"], value);
            is_clean(&talk.client);
        }
    }
}

fn waiting(session: &Session) -> Vec<String> {
    pending_approval_ids(session).unwrap().into_iter().collect()
}

/// A yes to the first question gives a second one, because something changed. Only a yes to this one starts the tool.
async fn asks_again(talk: &Talk, seen: &Seen, change: impl FnOnce()) -> Content {
    let first = questions(&talk.say("run").await).remove(0);
    change();
    let stale = talk.say(yes(&first)).await;
    assert_eq!(kinds(&stale.messages), ["function_approval_request"]);
    assert_eq!(count(seen), 0);
    assert_eq!(talk.client.calls(), 1);
    let second = questions(&stale).remove(0);
    let ids = [&first, &second].map(|one| one.as_approval_request().unwrap().id.clone());
    assert_ne!(ids[0], ids[1]);
    assert_eq!(waiting(&talk.session), std::slice::from_ref(&ids[1]));
    let call_of = |one: &Content| {
        let request = one.as_approval_request().unwrap();
        request
            .function_call
            .as_function_call()
            .unwrap()
            .call_id
            .clone()
    };
    assert_eq!(call_of(&first), call_of(&second));
    // The first answer counts one time.
    talk.say(yes(&first)).await;
    assert_eq!(count(seen), 0);
    assert_eq!(waiting(&talk.session), std::slice::from_ref(&ids[1]));
    second
}

#[tokio::test]
async fn test_changed_hidden_snapshot_requires_visible_second_approval() {
    for is_streamed in [false, true] {
        let session = Session::new();
        let policy = PolicyEnforcer::new().ask_person();
        let secure = agent_framework_security::SecureAgent::new(LabelTracker::new(), policy);
        let variables = secure.scope(&session).variables();
        let id = variables.store("original", &Label::untrusted()).unwrap();
        let (tool, seen) = restricted(json!({}));
        let client = calls_with(tool.name(), json!({"value": format!("[{id}]")}));
        let client = client.then(say("later"));
        let talk = Talk::with(client, secure).tool(&tool);
        let talk = talk.session(&session).streamed(is_streamed);
        let change = || {
            let key = "secure_agent";
            let mut state: Value = session.get(key).unwrap().unwrap();
            state["variables"][&id]["content"] = json!("changed").to_string().into();
            session.set(key, state);
        };
        let second = asks_again(&talk, &seen, change).await;
        has_result_and_text(&talk.say(yes(&second)).await);
        assert_eq!(seen.lock().unwrap()[0]["value"], "changed");
        assert_eq!(count(&seen), 1);
        assert_eq!(talk.client.calls(), 3);
        is_clean(&talk.client);
    }
}

#[tokio::test]
async fn test_principal_change_requires_visible_second_approval() {
    for is_streamed in [false, true] {
        let policy = json!({
            "max_allowed_confidentiality": "user_identity",
            PRINCIPALS: person("user-c"),
        });
        let (tool, seen) = restricted(policy);
        let client = calls_with(tool.name(), json!({"value": "payload"}));
        let talk = Talk::asking(client.then(say("later"))).tool(&tool);
        let talk = talk.streamed(is_streamed);
        let scope = talk.secure.scope(&talk.session);
        scope.set_context_label(&label_for("user-a")).unwrap();
        let change = || scope.set_context_label(&label_for("user-b")).unwrap();
        let second = asks_again(&talk, &seen, change).await;
        has_result_and_text(&talk.say(yes(&second)).await);
        assert_eq!(seen.lock().unwrap()[0]["value"], "payload");
    }
}
