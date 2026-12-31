//! `core/tests/core/test_harness_tool_approval.py`: the tests with the security middleware.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_core::{
    AgentExt as _, ChatContext, ChatRequest, MiddlewareSet, RunRequest, Session, Tool, from_fn,
};
use agent_framework_engine::{pending_approval_ids, pending_approvals};
use agent_framework_security::{Label, LabelTracker, PRINCIPALS, PolicyEnforcer, SecureAgent};
use agent_framework_testkit::{
    FakeClient, ManualClock, answer, contents, in_time, kinds, play_agent, reloaded, say,
};
use serde_json::{Value, json};

use crate::test_security::guard::{Guard, pending_below, restricted};
use crate::test_security::secured::{Talk, calls_with, sent};
use crate::test_security::{Seen, label_for, map, person, source};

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
    assert_eq!(finished_calls(client), 1);
}

/// How many calls the last request of the model has. Each one has its result, and there is no question.
fn finished_calls(client: &FakeClient) -> usize {
    let request = client.requests().pop().unwrap();
    let contents = contents(request.messages.visible());
    let (mut calls, mut results) = (Vec::new(), Vec::new());
    for content in contents {
        assert!(!content.type_name().contains("approval"));
        if let Some(call) = content.as_function_call() {
            calls.push(call.call_id.clone());
        }
        if let Some(result) = content.as_function_result() {
            results.push(result.call_id.clone());
        }
    }
    calls.sort_unstable();
    results.sort_unstable();
    assert_eq!(calls, results);
    calls.len()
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
        let secure = SecureAgent::new(LabelTracker::new(), policy);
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

/// A call with an id of its own, because services use a `call_id` again.
fn occurrence(id: &str, call_id: &str, name: &str, arguments: Value) -> Content {
    let mut call = Content::function_call(call_id, name, map(arguments));
    call.as_function_call_mut().unwrap().id = Some(id.to_owned());
    call
}

/// The id of a question, and the own id of its call.
fn ids(question: &Content) -> (&str, &str) {
    let request = question.as_approval_request().unwrap();
    let call = request.function_call.as_function_call().unwrap();
    (&request.id, call.id.as_deref().unwrap())
}

fn about<'a>(questions: &'a [Content], occurrence: &str) -> &'a Content {
    let mut questions = questions.iter();
    questions.find(|one| ids(one).1 == occurrence).unwrap()
}

#[tokio::test]
async fn test_replacement_approval_preserves_unanswered_reused_call_id_sibling() {
    let session = Session::new();
    let policy = PolicyEnforcer::new().ask_person();
    let secure = SecureAgent::new(LabelTracker::new(), policy);
    let variables = secure.scope(&session).variables();
    let [first, second] =
        ["first", "second"].map(|text| variables.store(text, &Label::untrusted()).unwrap());
    let (tool, seen) = restricted(json!({}));
    let call = |id, variable: &str| {
        let arguments = json!({"value": format!("[{variable}]")});
        occurrence(id, "reused-call", tool.name(), arguments)
    };
    let calls = vec![
        call("first-occurrence", &first),
        call("second-occurrence", &second),
    ];
    let client = FakeClient::new([answer(calls)]);
    let talk = Talk::with(client, secure).tool(&tool).session(&session);
    let asked = questions(&talk.say("run both").await);
    let key = "secure_agent";
    let mut state: Value = session.get(key).unwrap().unwrap();
    state["variables"][&first]["content"] = json!("changed").to_string().into();
    session.set(key, state);

    let stale = about(&asked, "first-occurrence");
    let resumed = questions(&talk.say(yes(stale)).await);
    assert_eq!(count(&seen), 0);
    let replacement = about(&resumed, "first-occurrence");
    assert_ne!(ids(replacement).0, ids(stale).0);
    let sibling = about(&asked, "second-occurrence");
    assert_eq!(about(&resumed, "second-occurrence"), sibling);
    let expected = BTreeSet::from([ids(replacement).0.to_owned(), ids(sibling).0.to_owned()]);
    assert_eq!(BTreeSet::from_iter(waiting(&session)), expected);
}

#[tokio::test]
async fn test_dynamic_policy_approval_partitions_safe_sibling_result_roles() {
    for is_streamed in [false, true] {
        let session = Session::new();
        let policy = PolicyEnforcer::new().ask_person();
        let secure = SecureAgent::new(LabelTracker::new(), policy);
        let variables = secure.scope(&session).variables();
        let id = variables.store("hidden payload", &Label::untrusted());
        let trusted = json!({"source_integrity": "trusted"});
        let text = |text| vec![Content::text(text)];
        let (safe, safe_seen) = source("safe_tool", trusted.clone(), text("safe result"));
        let (guarded, seen) = source("guarded_sink", trusted, text("guarded result"));
        let hidden = json!({"value": format!("[{}]", id.unwrap())});
        let calls = vec![
            occurrence("safe-occurrence", "safe-call", safe.name(), json!({})),
            occurrence("guarded-occurrence", "guarded-call", guarded.name(), hidden),
        ];
        let client = FakeClient::new([answer(calls), say("done")]);
        let talk = Talk::with(client, secure).tool(&safe).tool(&guarded);
        let talk = talk.session(&session).streamed(is_streamed);

        let agent = talk.builder.clone().build().unwrap();
        let mut request = RunRequest::new("run mixed");
        request.session = Some(session.clone());
        let played = play_agent(&agent, request, is_streamed).await;
        let first = played.end.unwrap();
        let is_new = |kinds: &[&str]| {
            let new = ["function_result", "function_approval_request"];
            kinds.iter().any(|kind| new.contains(kind))
        };
        let parts = played.updates.iter().map(|update| {
            let kinds: Vec<_> = update.contents.iter().map(Content::type_name).collect();
            (update.role.clone(), kinds)
        });
        let parts: Vec<_> = parts.filter(|(_, kinds)| is_new(kinds)).collect();
        let expected = [
            (Role::TOOL, vec!["function_result"]),
            (Role::ASSISTANT, vec!["function_approval_request"]),
        ];
        let expected_parts = expected.clone().map(|(role, kinds)| (Some(role), kinds));
        if is_streamed {
            assert_eq!(parts, expected_parts);
        }
        let messages = first.messages.iter();
        let messages = messages.map(|one| (one.role.clone(), kinds([one])));
        let messages: Vec<_> = messages.filter(|(_, kinds)| is_new(kinds)).collect();
        assert_eq!(messages, expected);
        assert_eq!([count(&safe_seen), count(&seen)], [1, 0]);

        talk.say(yes(&questions(&first)[0])).await;
        assert_eq!([count(&safe_seen), count(&seen)], [1, 1]);
        assert_eq!(seen.lock().unwrap()[0]["value"], "hidden payload");
    }
}

/// A question gets too old, or a newer one takes its place. Then a yes gives a new question, also after the session was saved.
#[tokio::test]
async fn test_policy_reapproval_is_visible_persisted_and_executes_once() {
    for (is_evicted, is_streamed) in [(false, false), (false, true), (true, false), (true, true)] {
        let clock = ManualClock::new();
        let lifetime = (!is_evicted).then_some(Duration::from_secs(10));
        let policy = PolicyEnforcer::new().ask_person();
        let policy = policy.max_pending_approvals(NonZeroUsize::MIN);
        let policy = policy.approval_lifetime(lifetime);
        let policy = policy.clock(Arc::new(clock.clone()));
        let (tool, seen) = restricted(json!({}));
        let mut calls = vec![occurrence("policy", "call-1", tool.name(), json!({}))];
        if is_evicted {
            calls.push(occurrence("other", "call-2", tool.name(), json!({})));
        }
        let all = calls.len();
        let later = ["done", "after the old answer", "after another one"].map(say);
        let client = FakeClient::new([answer(calls)].into_iter().chain(later));
        let secure = SecureAgent::new(LabelTracker::new(), policy);
        let mut talk = Talk::with(client, secure).tool(&tool).streamed(is_streamed);
        let scope = talk.secure.scope(&talk.session);
        scope.restrict(&Label::untrusted()).unwrap();

        let asked = questions(&talk.say("run").await);
        assert_eq!((asked.len(), count(&seen)), (all, 0));
        let known = pending_below(&talk.session, "secure_agent");
        clock.advance(Duration::from_secs(10));
        let is_old = |one: &&Content| !is_evicted || !known.contains(&ids(one).1.to_owned());
        let old = asked.iter().find(is_old).unwrap();
        let mut answers = yes(old);
        let others = asked.iter().filter(|one| ids(one) != ids(old));
        let refusals = others.map(|one| one.to_approval_response(false).unwrap());
        answers.contents.extend(refusals);
        let stale = talk.say(answers).await;
        let shown = kinds(&stale.messages);
        let count_of = |kind: &str| shown.iter().filter(|known| **known == kind).count();
        assert_eq!(count_of("function_approval_request"), 1);
        assert_eq!(count_of("function_result"), usize::from(is_evicted));
        assert_eq!((count(&seen), talk.client.calls()), (0, 1));
        let new = questions(&stale).remove(0);
        assert_ne!(ids(&new).0, ids(old).0);
        assert_eq!(ids(&new).1, ids(old).1);
        let saved = pending_approvals(&talk.session).unwrap();
        assert_eq!(saved.keys().collect::<Vec<_>>(), [ids(&new).0]);

        talk.session = reloaded(&talk.session);
        talk.say(yes(old)).await;
        assert_eq!((count(&seen), talk.client.calls()), (0, 2));
        assert_eq!(pending_approvals(&talk.session).unwrap(), saved);

        has_result_and_text(&talk.say(yes(&new)).await);
        assert_eq!((count(&seen), talk.client.calls()), (1, 3));
        assert_eq!(finished_calls(&talk.client), all);

        talk.say(yes(old)).await;
        assert_eq!((count(&seen), talk.client.calls()), (1, 4));
        assert_eq!(waiting(&talk.session), Vec::<String>::new());
        assert_eq!(finished_calls(&talk.client), all);
    }
}
