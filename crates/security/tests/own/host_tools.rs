//! The policy of a tool that the caller runs. No middleware is around such a call.

use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_core::{AgentExt as _, Tool};
use agent_framework_engine::answer_to;
use agent_framework_security::{
    Confidentiality, Integrity, Label, LabelTracker, PolicyEnforcer, SecureAgent,
};
use agent_framework_testkit::{FakeClient, in_time, say};
use serde_json::json;

use super::{Talk, calls, map, strict};

/// The caller sends a mail. Only trusted and public data may go out.
fn sends() -> Tool {
    let policy = json!({"max_allowed_confidentiality": "public"});
    let tool = Tool::declaration("send", "", json!({"type": "object"}));
    tool.change(|spec| spec.additional_properties = map(policy))
}

fn talk(policy: PolicyEnforcer, tool: &Tool) -> Talk {
    let client = FakeClient::new([calls("send", json!({"value": "x"})), say("done")]);
    let talk = Talk::with(client, SecureAgent::new(LabelTracker::new(), policy));
    talk.tool(tool)
}

fn asked(answer: &AgentResponse) -> Content {
    let requests: Vec<&Content> = answer.user_input_requests().collect();
    let [request] = requests[..] else {
        panic!("not one request: {requests:?}");
    };
    request.clone()
}

fn yes(request: &Content) -> Message {
    let answer = request.to_approval_response(true).unwrap();
    Message::new(Role::USER, vec![answer])
}

#[tokio::test]
async fn a_blocked_call_ends_the_run_and_the_caller_does_not_get_it() {
    for has_own_question in [false, true] {
        let tool = if has_own_question {
            sends().needs_approval()
        } else {
            sends()
        };
        let mut talk = talk(PolicyEnforcer::new(), &tool);
        let scope = talk.secure.scope(&talk.session);
        scope.set_context_label(&strict()).unwrap();
        let answer = talk.say("Go").await;
        assert_eq!(answer.user_input_requests().count(), 0);
        let shown = format!("{:?}", answer.messages);
        assert!(shown.contains("Policy violation"), "{shown}");
        assert_eq!(talk.client.requests().len(), 1);
        assert_eq!(scope.audit_log().unwrap().len(), 2);
        // The text is one of the framework, so the conversation goes on with the same label.
        talk.restart();
        assert_eq!(talk.say("And now?").await.text(), "done");
        assert_eq!(talk.label(), strict());
    }
}

/// The person sees the reason. The yes counts for this call one time, and only while the labels are the same.
#[tokio::test]
async fn a_person_decides_before_the_caller_gets_the_call() {
    let mut talk = talk(PolicyEnforcer::new().ask_person(), &sends());
    let scope = talk.secure.scope(&talk.session);
    scope.set_context_label(&strict()).unwrap();
    let request = asked(&talk.say("Go").await);
    assert!(request.as_approval_request().is_some(), "{request:?}");
    assert_eq!(request.additional_properties["policy_violation"], true);

    // Something else is known about the conversation now, so it is another question.
    talk.restart();
    let scope = talk.secure.scope(&talk.session);
    let public = Label::new(Integrity::Untrusted, Confidentiality::Public);
    scope.set_context_label(&public).unwrap();
    let second = asked(&talk.say(yes(&request)).await);
    let ids = [&request, &second].map(|one| one.as_approval_request().unwrap().id.clone());
    assert_ne!(ids[0], ids[1]);

    talk.restart();
    let call = asked(&talk.say(yes(&second)).await);
    assert_eq!(call.as_function_call().unwrap().name, "send");
    let result = answer_to(&call, "sent").unwrap();
    talk.restart();
    let answer = talk.say(Message::tool(vec![result])).await;
    assert_eq!(answer.text(), "done");
}

/// The label got stricter while a person thought about the question of the tool itself.
#[tokio::test]
async fn the_policy_looks_again_when_a_person_approved_the_tool() {
    let talk = talk(PolicyEnforcer::new(), &sends().needs_approval());
    let request = asked(&talk.say("Go").await);
    let scope = talk.secure.scope(&talk.session);
    scope.set_context_label(&strict()).unwrap();
    let answer = talk.say(yes(&request)).await;
    assert_eq!(answer.user_input_requests().count(), 0);
    assert_eq!(talk.client.requests().len(), 1);
}

#[tokio::test]
async fn a_policy_that_warns_or_is_off_lets_the_call_pass() {
    let warns = SecureAgent::new(LabelTracker::new(), PolicyEnforcer::new().only_warn());
    let is_off = SecureAgent::default().without_policy();
    for secure in [warns, is_off] {
        let client = FakeClient::new([calls("send", json!({}))]);
        let talk = Talk::with(client, secure).tool(&sends());
        let scope = talk.secure.scope(&talk.session);
        scope.set_context_label(&strict()).unwrap();
        let agent = talk.agent.clone().build().unwrap();
        let answer = in_time(agent.run("Go").session(&talk.session))
            .await
            .unwrap();
        assert_eq!(asked(&answer).as_function_call().unwrap().name, "send");
    }
}
