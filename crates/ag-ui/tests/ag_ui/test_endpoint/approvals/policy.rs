//! A yes of a person does not replace the rules of the program.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::session_id;
use agent_framework_agent::ChatAgentBuilder;
use agent_framework_core::types::{Content, ErrorKind, JsonMap, Message, Role};
use agent_framework_core::{
    AgentContext, AgentExt, Halt, Middleware, MiddlewareFuture, MiddlewareSet, Next, Session,
    ToolCall, ToolContext, Turn, from_fn,
};
use agent_framework_testkit::{Reply, in_time};

use super::surfaces::{Surfaces, never_paints};
use super::*;

/// `(id of the session, principal)` of each refused call.
type Refused = Arc<Mutex<Vec<(Option<String>, Option<Value>)>>>;

/// Refuses each call.
#[derive(Clone, Default)]
struct Deny(Refused);

/// The agent with this rule. The rule is of the agent, or a provider brings it.
fn ruled(agent: ChatAgentBuilder, deny: &Deny, is_in_provider: bool) -> ChatAgent {
    let deny = deny.clone();
    let agent = if is_in_provider {
        let before = move |turn: &mut Turn| turn.add_tool_middleware(deny.clone());
        agent.provider(Provider::new("authorization").before(before))
    } else {
        agent.middleware(MiddlewareSet::new().with_tool(deny))
    };
    agent.name("test_agent").build().unwrap()
}

impl Middleware<ToolCall> for Deny {
    fn handle<'a>(
        &'a self,
        call: &'a mut ToolCall,
        _: Next<'a, ToolCall>,
    ) -> MiddlewareFuture<'a, ToolCall> {
        let session = call.context.session.as_ref();
        let session = session.map(|session| session.id().to_owned());
        let principal = call.context.values.json("principal").cloned();
        self.0.lock().unwrap().push((session, principal));
        Box::pin(std::future::ready(Err(abort(
            "principal is not authorized",
        ))))
    }
}

#[tokio::test]
async fn test_endpoint_agent_approval_resume_preserves_agent_function_policy() {
    for surfaces in Surfaces::ALL {
        for is_in_provider in [false, true] {
            check_policy_after_yes(surfaces, is_in_provider).await;
        }
    }
}

async fn check_policy_after_yes(surfaces: Surfaces, is_in_provider: bool) {
    let ran = Ran::new();
    let deny = Deny::default();
    let wants = || {
        let value = json!({"value": "classified"});
        calls("protected_action", "provider-protected", value)
    };
    let client = FakeClient::new([wants(), wants()]);
    let agent = ChatAgent::builder(client.clone());
    let agent = agent.tools(ran.guarded("protected_action", &["value"], "completed"));
    let agent = ruled(agent, &deny, is_in_provider);
    let screen = surfaces.around(agent.clone(), &never_paints(), AgUiOptions::new());
    let talk = Talk::new(screen, "thread-policy");
    let questions = talk.ask("Perform the protected action").await;
    assert_eq!(len(&questions), 1);

    let events = talk.resume(&[agree(questions[0]["id"].clone())]).await;
    assert_eq!(codes(&events), json!(["MiddlewareFailure"]));
    assert_eq!(results_in(&events), json!([]));
    assert_eq!(ran.all(), [""; 0]);
    let id = session_id(Some(SCOPE), "thread-policy");
    assert_eq!(*deny.0.lock().unwrap(), [(Some(id), None)]);

    // The agent alone does the same.
    let session = Session::with_id("direct-policy");
    let run = agent.run("Perform the protected action").session(&session);
    let paused = in_time(run).await.unwrap();
    let asked = paused.messages.iter().flat_map(|message| &message.contents);
    let mut asked = asked.filter(|content| content.as_approval_request().is_some());
    let yes = asked.next().expect("a question").to_approval_response(true);
    let answer = Message::new(Role::USER, vec![yes.unwrap()]);
    let error = in_time(agent.run(answer).session(&session)).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::MiddlewareFailure);
    assert_eq!(ran.all(), [""; 0]);
    let seen = deny.0.lock().unwrap().last().cloned();
    assert_eq!(seen, Some((Some("direct-policy".to_owned()), None)));
}

/// A surface beside the call does not open a way around the rule.
#[tokio::test]
async fn test_endpoint_a2ui_mixed_batch_preserves_agent_function_policy() {
    for surfaces in [Surfaces::Manual, Surfaces::Automatic] {
        for is_in_provider in [false, true] {
            let ran = Ran::new();
            let deny = Deny::default();
            let value = json!({"value": "classified"});
            let protected = call("protected_action", "provider-protected", value);
            let surface = call("generate_a2ui", "provider-generate", "{}");
            let client = FakeClient::new([
                reply(&[json!([protected, surface])]),
                reply(&[json!([protected])]),
            ]);
            let agent = ChatAgent::builder(client);
            let agent = agent.tools(ran.free("protected_action", &["value"], "completed"));
            let agent = ruled(agent, &deny, is_in_provider);
            let designer = never_paints();
            let screen = surfaces.around(agent.clone(), &designer, AgUiOptions::new());
            let events = Talk::new(screen, "thread-mixed")
                .say("Perform and render")
                .await;
            assert_eq!(codes(&events), json!(["MiddlewareFailure"]));
            assert_eq!(results_in(&events), json!([]));
            assert_eq!((ran.all().len(), designer.calls()), (0, 0));
            let id = session_id(Some(SCOPE), "thread-mixed");
            assert_eq!(*deny.0.lock().unwrap(), [(Some(id), None)]);

            let error = in_time(agent.run("Perform the protected action")).await;
            assert_eq!(error.unwrap_err().kind(), ErrorKind::MiddlewareFailure);
            assert_eq!(ran.all(), [""; 0]);
        }
    }
}

#[tokio::test]
async fn test_endpoint_approval_honors_agent_middleware_before_execution() {
    let ran = Ran::new();
    let is_closed = Arc::new(AtomicBool::new(false));
    let closed = Arc::clone(&is_closed);
    let admit = from_fn(move |context: &mut AgentContext, next| {
        let is_closed = closed.load(Ordering::SeqCst);
        Box::pin(async move {
            if is_closed {
                return Err(Halt::Fail(denied("Run denied")));
            }
            next.run(context).await
        })
    });
    let action = json!([call_with_id("action", "action", "action-call", "{}")]);
    let agent = ChatAgent::builder(FakeClient::new([reply(&[action])]))
        .tools(ran.guarded("action", &[], "Done"))
        .middleware(MiddlewareSet::new().with_agent(admit));
    let talk = Talk::new(AgUiAgent::new(agent.build().unwrap()), "admit-run");
    let questions = talk.ask("Act").await;
    is_closed.store(true, Ordering::SeqCst);
    let events = talk.resume(&[agree(questions[0]["id"].clone())]).await;
    assert_eq!(codes(&events), json!(["MiddlewareFailure"]));
    assert_eq!(ran.all(), [""; 0]);
    assert_eq!(results_in(&events), json!([]));
}

#[tokio::test]
async fn test_endpoint_approved_tool_and_continuation_share_provider_preparation() {
    let generation = AtomicUsize::new(0);
    let provider = Provider::new("preparation").before(move |turn| {
        let now = generation.fetch_add(1, Ordering::SeqCst) + 1;
        turn.add_tool_middleware(from_fn(move |call: &mut ToolCall, next| {
            call.context.values = call.context.values.clone().with_json("preparation", now);
            Box::pin(async move { next.run(call).await })
        }));
        let text = format!("Prepared context {now}");
        turn.add_messages(
            "preparation",
            [Message::new(Role::SYSTEM, vec![Content::text(text)])],
        );
    });
    let run = |_: JsonMap, context: ToolContext| {
        let preparation = context.values.json("preparation").cloned().unwrap();
        std::future::ready(format!("Executed with preparation {preparation}"))
    };
    let action = Tool::with_schema("approved_action", "", json!({"type": "object"}), run);
    let end = Reply::decide(|request| {
        let messages = messages_of(request);
        let results = of_type(&contents_in(&messages), "function_result");
        let mut texts = request.messages.visible().map(Message::text);
        let prepared = texts.find(|text| text.starts_with("Prepared context "));
        says(&format!(
            "{}; {}",
            prepared.unwrap(),
            text(&results[0]["result"])
        ))
    });
    let client = FakeClient::new([calls("approved_action", "approved-action", "{}"), end]);
    let agent = ChatAgent::builder(client)
        .provider(provider)
        .tools(action.needs_approval());
    let talk = Talk::new(AgUiAgent::new(agent.build().unwrap()), "prepared-run");
    let questions = talk.ask("Act").await;
    let events = talk.resume(&[agree(questions[0]["id"].clone())]).await;
    no_error(&events);
    let parts = each(&of_type(&events, "TEXT_MESSAGE_CONTENT"), "delta");
    let said: String = items(&parts).map(text).collect();
    assert_eq!(said, "Prepared context 2; Executed with preparation 2");
}
