//! Only the tool of a handoff moves the conversation.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, Result};
use agent_framework_core::{BoxFuture, ContextProvider, ToolCall, ToolError, Turn, from_fn};
use agent_framework_orchestrations::HandoffBuilder;
use agent_framework_testkit::{FakeClient, Reply, answer, results, say, tool};
use agent_framework_workflows::WorkflowEvent;

use super::{agent, asked, built, handoff, model, received, sent, user_question};
use crate::common::{done, pairs, streamed};

const GIVES: &str = r#"{"handoff_to":"specialist"}"#;

fn calls(contents: Vec<Content>) -> Reply {
    Reply::from(answer(contents))
}

async fn all_events(builder: &HandoffBuilder, is_streamed: bool) -> Vec<WorkflowEvent> {
    let run = builder.build().unwrap().run("route".to_owned());
    if is_streamed {
        return streamed(run).await;
    }
    done(run).await.events().to_vec()
}

/// What a policy does with each call.
type Policy = fn(&mut ToolCall) -> Result<bool, ToolError>;

/// Gives the agent a policy in each run.
struct Provider {
    policy: Policy,
    seen: Arc<Mutex<Vec<String>>>,
}

impl ContextProvider for Provider {
    fn id(&self) -> &'static str {
        "policy"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let (policy, seen) = (self.policy, Arc::clone(&self.seen));
        turn.add_tool_middleware(from_fn(move |call: &mut ToolCall, next| {
            seen.lock().unwrap().push(call.tool().name().to_owned());
            Box::pin(async move {
                if policy(call)? {
                    next.run(call).await?;
                }
                Ok(())
            })
        }));
        Box::pin(std::future::ready(Ok(())))
    }
}

/// A team in which the first agent has this policy. Gives the team, the names of the calls that the policy saw, and the second model.
fn with_policy(
    triage: &FakeClient,
    policy: Policy,
) -> (HandoffBuilder, Arc<Mutex<Vec<String>>>, FakeClient) {
    let seen = Arc::default();
    let provider = Provider {
        policy,
        seen: Arc::clone(&seen),
    };
    let first = built(triage, "triage").provider(provider).build().unwrap();
    let client = model("specialist", None);
    let builder = HandoffBuilder::new([&first, &agent(&client, "specialist")]);
    (builder.start_agent(&first), seen, client)
}

/// The run ends with the result of the tool. No model reads it in this turn.
#[tokio::test]
async fn test_auto_handoff_middleware_intercepts_handoff_tool_call() {
    let client = FakeClient::new([calls(vec![handoff("specialist", "handoff-call")])]);
    let (builder, _, specialist) = with_policy(&client, |_| Ok(true));
    let events = all_events(&builder, false).await;
    assert_eq!(sent(&events), pairs(&[("triage", "specialist")]));
    assert_eq!((client.calls(), specialist.calls()), (1, 1));
}

#[tokio::test]
async fn test_auto_handoff_middleware_calls_next_for_non_handoff_tool() {
    let regular = tool("regular_tool", &[], |_| "ok".to_owned());
    let client = FakeClient::new([
        calls(vec![Content::function_call("one", "regular_tool", "{}")]),
        say("done").into(),
    ]);
    let first = built(&client, "triage").tools([regular.clone()]);
    let first = first.build().unwrap();
    let builder = HandoffBuilder::new([&first, &agent(&model("other", None), "other")]);
    let events = all_events(&builder.start_agent(&first), false).await;
    assert_eq!(regular.call_count(), 1);
    assert_eq!(sent(&events), []);
    let last = received(&client, 1);
    assert_eq!(results(&last), [("one", "ok")]);
}

/// A result of another tool that looks like the one of a handoff.
#[tokio::test]
async fn test_handoff_requires_correlated_generated_function_call() {
    let ordinary = tool("ordinary", &[], |_| GIVES.to_owned());
    let done_by_service = {
        let mut call = handoff("specialist", "ordinary-call");
        if let Some(call) = call.as_function_call_mut() {
            call.informational_only = true;
        }
        let result = Content::function_result("ordinary-call", GIVES);
        calls(vec![call, result, Content::text("done")])
    };
    let own = calls(vec![Content::function_call(
        "ordinary-call",
        "ordinary",
        "{}",
    )]);
    for replies in [vec![own, say("done").into()], vec![done_by_service]] {
        let client = FakeClient::new(replies);
        let first = built(&client, "triage").tools([ordinary.clone()]);
        let first = first.build().unwrap();
        let specialist = model("specialist", None);
        let builder = HandoffBuilder::new([&first, &agent(&specialist, "specialist")]);
        let events = all_events(&builder.start_agent(&first), false).await;
        assert_eq!(&*user_question(&events).0.source_executor_id, "triage");
        assert_eq!((sent(&events), specialist.calls()), (vec![], 0));
    }
    assert_eq!(ordinary.call_count(), 1);
}

/// A policy that changes the result cannot send the conversation to another agent.
#[tokio::test]
async fn test_handoff_requires_interceptor_provenance_and_matching_target() {
    let replies = || {
        let call = handoff("specialist", "handoff-call");
        FakeClient::new([calls(vec![call]), say("done").into()])
    };
    let other: Policy = |_| {
        let result = Content::text(r#"{"handoff_to":"other"}"#);
        Err(ToolError::EndRun(Some(vec![result])))
    };
    let forged: Policy = |call| {
        call.output = Some(vec![Content::text(GIVES)]);
        Ok(false)
    };
    for policy in [other, forged] {
        let (builder, _, specialist) = with_policy(&replies(), policy);
        let events = all_events(&builder, false).await;
        assert_eq!(&*user_question(&events).0.source_executor_id, "triage");
        assert_eq!((sent(&events), specialist.calls()), (vec![], 0));
    }
    let (builder, _, specialist) = with_policy(&replies(), |_| Ok(true));
    let events = all_events(&builder, false).await;
    assert_eq!(sent(&events), pairs(&[("triage", "specialist")]));
    assert_eq!(specialist.calls(), 1);
}

#[tokio::test]
async fn test_handoff_allows_sequentially_reused_function_call_id() {
    let ordinary = tool("ordinary_tool", &[], |_| "done".to_owned());
    let call = Content::function_call("reused-call", "ordinary_tool", "{}");
    let client = FakeClient::new([
        calls(vec![call]),
        calls(vec![handoff("specialist", "reused-call")]),
    ]);
    let first = built(&client, "triage").tools([ordinary.clone()]);
    let first = first.build().unwrap();
    let specialist = model("specialist", None);
    let builder = HandoffBuilder::new([&first, &agent(&specialist, "specialist")]);
    let events = all_events(&builder.start_agent(&first), false).await;
    assert_eq!(ordinary.call_count(), 1);
    assert_eq!(sent(&events), pairs(&[("triage", "specialist")]));
}

/// The model wants a mail and a handoff at once, and the mail needs a person. Nothing moves before the answer.
#[tokio::test]
async fn test_handoff_provenance_survives_approval_suspension() {
    let mail = tool("send_mail", &[], |_| "sent".to_owned()).needs_approval();
    let call = Content::function_call("mail-call", "send_mail", "{}");
    let client = FakeClient::new([calls(vec![call, handoff("specialist", "handoff-call")])]);
    let first = built(&client, "triage").tools([mail.clone()]);
    let first = first.build().unwrap();
    let specialist = model("specialist", None);
    let builder = HandoffBuilder::new([&first, &agent(&specialist, "specialist")]);
    let workflow = builder.start_agent(&first).build().unwrap();
    let events = streamed(workflow.run("route".to_owned())).await;
    assert_eq!((sent(&events), specialist.calls()), (vec![], 0));
    let mut run = workflow.resume();
    for request in asked(&events) {
        let question: Content = request.data.get().unwrap();
        let yes = question.to_approval_response(true).unwrap();
        run = run.answer(request.request_id.clone(), yes);
    }
    let events = streamed(run).await;
    assert_eq!(mail.call_count(), 1);
    assert_eq!(sent(&events), pairs(&[("triage", "specialist")]));
    assert_eq!(&*user_question(&events).0.source_executor_id, "specialist");
}

#[tokio::test]
async fn test_context_provider_function_middleware_runs_before_auto_handoff() {
    for is_streamed in [false, true] {
        let client = model("triage", Some("specialist"));
        let (builder, seen, _) = with_policy(&client, |_| Ok(true));
        let events = all_events(&builder, is_streamed).await;
        assert_eq!(*seen.lock().unwrap(), ["handoff_to_specialist"]);
        assert_eq!(sent(&events), pairs(&[("triage", "specialist")]));
    }
}

#[tokio::test]
async fn test_context_provider_policy_can_block_auto_handoff() {
    for is_streamed in [false, true] {
        let client = model("triage", Some("specialist"));
        let (builder, seen, specialist) = with_policy(&client, |_| {
            let denied = Content::text(r#"{"error":"handoff denied"}"#);
            Err(ToolError::EndRun(Some(vec![denied])))
        });
        let events = all_events(&builder, is_streamed).await;
        assert_eq!(*seen.lock().unwrap(), ["handoff_to_specialist"]);
        assert_eq!((sent(&events), specialist.calls()), (vec![], 0));
        assert_eq!(&*user_question(&events).0.source_executor_id, "triage");
    }
}
