//! An agent gets the conversation back.

use std::sync::Arc;

use agent_framework_core::types::{AgentResponse, ChatResponse, Content, Message, Role};
use agent_framework_core::{Agent as _, AgentExt as _, Session, Tool};
use agent_framework_orchestrations::{HandoffAgentUserRequest, HandoffBuilder};
use agent_framework_testkit::{FakeClient, Reply, answer, broken_pair, in_time, say, tool};
use agent_framework_workflows::{CheckpointStorage as _, InMemoryCheckpointStorage};
use serde_json::json;

use crate::common::{done, streamed};
use crate::handoff::{
    agent, asks, built, gives, hands, pair, question, received, run, team, tools,
};

/// The team ends after an answer with this text.
fn until(builder: HandoffBuilder, end: &'static str) -> HandoffBuilder {
    builder.termination_condition(move |messages| messages.iter().any(|one| one.text() == end))
}

/// Calls, results and texts in their order.
fn sequence(messages: &[Message]) -> Vec<String> {
    let steps = messages.iter().map(|message| {
        let mut tools = tools(std::slice::from_ref(message));
        tools
            .pop()
            .unwrap_or_else(|| format!("text:{}", message.text()))
    });
    steps.collect()
}

/// The caller of a team that is an agent gets only the texts of the assistant, as in Python. .NET also shows it the calls.
async fn as_agent(builder: &HandoffBuilder, is_streamed: bool, last: &str) {
    let agent = builder.build().unwrap().as_agent().build().unwrap();
    assert_eq!(agent.info().name.as_deref(), Some("Handoff"));
    let session = Session::new();
    let run = agent.run("abc").session(&session);
    let answer = in_time(async {
        if is_streamed {
            run.stream().finish().await
        } else {
            run.await
        }
    });
    let messages = answer.await.unwrap().messages;
    assert_eq!(tools(&messages).len(), 0);
    assert_eq!(messages.last().unwrap().text(), last);
}

/// All messages of the answers, for the reader of the workflow itself.
async fn answers(builder: &HandoffBuilder) -> Vec<String> {
    let result = done(builder.build().unwrap().run("abc".to_owned())).await;
    let answers = result.outputs::<AgentResponse>().into_iter();
    let messages: Vec<Message> = answers.flat_map(|answer| answer.messages).collect();
    sequence(&messages)
}

#[tokio::test]
async fn handoffs_multiple_transfers_as_agent_preserves_call_result_order_async() {
    const LAST: &str = "Hello from agent3";
    let builder = || {
        let routes = |text: &str, target, id| {
            FakeClient::new([answer(vec![Content::text(text), hands(target, id)])])
        };
        let first = routes("Routing to second agent", "secondAgent", "call1");
        let second = routes("Routing to third agent", "thirdAgent", "call2");
        let third = FakeClient::new([say(LAST)]);
        let agents = [
            ("initialAgent", &first),
            ("secondAgent", &second),
            ("thirdAgent", &third),
        ];
        until(team(agents), LAST)
    };
    as_agent(&builder(), false, LAST).await;
    as_agent(&builder(), true, LAST).await;
    let expected = ["call:call1", "result:call1", "call:call2", "result:call2"];
    let answers = answers(&builder()).await;
    assert_eq!(answers[..4], expected);
    assert_eq!(answers[4..], [format!("text:{LAST}")]);
}

#[tokio::test]
async fn handoffs_return_to_initial_agent_as_agent_keeps_invocations_separate_async() {
    const LAST: &str = "Final response";
    let builder = || {
        let first = FakeClient::new([gives("secondAgent", "call1"), say(LAST).into()]);
        let second = FakeClient::new([gives("initialAgent", "call2")]);
        let builder = team([("initialAgent", &first), ("secondAgent", &second)]);
        until(builder, LAST)
    };
    as_agent(&builder(), false, LAST).await;
    let expected = ["call:call1", "result:call1", "call:call2", "result:call2"];
    let answers = answers(&builder()).await;
    assert_eq!(answers[..4], expected);
    assert_eq!(answers[4..], [format!("text:{LAST}")]);
}

/// The first agent did something and gave the conversation away. It gets it back with the result of its handoff, as in Python. .NET
/// adds a message of the user that tells the model to go on.
#[tokio::test]
async fn handoffs_return_to_initial_agent_continues_without_repeating_completed_action_async() {
    const REQUEST: &str = "Place my order and check its shipping status with the specialist.";
    for with_reasoning in [false, true] {
        let step = |thought: &str, target, id| {
            let mut contents = vec![hands(target, id)];
            if with_reasoning {
                contents.insert(0, Content::reasoning(thought));
            }
            Reply::from(answer(contents))
        };
        let call = |id: &str, name: &str| {
            Reply::from(answer(vec![Content::function_call(id, name, "{}")]))
        };
        let order = tool("place_order", &[], |_| "Order placed.".to_owned());
        let status = tool("get_order_status", &[], |_| "shipped".to_owned());
        let first = FakeClient::new([
            call("place-order", "place_order"),
            step(
                "The specialist should handle it.",
                "specialist",
                "initial-handoff",
            ),
            call("ordinary-tool-call", "get_order_status"),
            say("Your order has shipped.").into(),
        ]);
        let special = FakeClient::new([step("Back.", "initialAgent", "specialist-handoff")]);
        let one = built(&first, "initialAgent").tools([order.clone(), status.clone()]);
        let one = one.build().unwrap();
        let builder = HandoffBuilder::new([&one, &agent(&special, "specialist")]);
        let events = run(&builder.start_agent(&one), REQUEST).await;
        assert_eq!(
            asks(&events),
            pair("initialAgent", "Your order has shipped.")
        );
        assert_eq!((order.call_count(), status.call_count()), (1, 1));
        let returning = received(&first, 2);
        assert_eq!(broken_pair(&returning), None);
        let last = returning.last().unwrap();
        assert_eq!(last.role, Role::TOOL);
        assert_eq!(
            tools(std::slice::from_ref(last)),
            ["result:initial-handoff"]
        );
        let asked = returning.iter().filter(|one| one.text() == REQUEST);
        assert_eq!(asked.count(), 1);
    }
}

/// The specialist waits for something outside, or for the person. After a restart it gives the conversation back.
#[tokio::test]
async fn handoffs_return_after_checkpoint_continues_only_without_new_user_input_async() {
    const ORIGINAL: &str = "What is the status of my order?";
    const NEW: &str = "When will it arrive?";
    for new_input in [false, true] {
        let first = FakeClient::new([
            gives("specialist", "initial-handoff"),
            say("Request answered.").into(),
        ]);
        let waits: ChatResponse = if new_input {
            say("I can help with that order.")
        } else {
            answer(vec![Content::function_call(
                "external",
                "check_order",
                "{}",
            )])
        };
        let back = gives("initialAgent", "specialist-handoff");
        let special = FakeClient::new([waits.into(), back]);
        let schema = json!({"type": "object", "properties": {}});
        let external = Tool::declaration("check_order", "Check the order", schema);
        let one = agent(&first, "initialAgent");
        let two = built(&special, "specialist").tools([external]);
        let storage = Arc::new(InMemoryCheckpointStorage::new());
        let shared: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
        let builder = HandoffBuilder::new([&one, &two.build().unwrap()]);
        let builder = builder.start_agent(&one).checkpoints(shared);
        let asked = question(&run(&builder, ORIGINAL).await);

        let saved = storage.latest("Handoff").await.unwrap().unwrap();
        let resumed = builder.build().unwrap().resume();
        let resumed = resumed.checkpoint(saved.checkpoint_id);
        let resumed = if new_input {
            let more = HandoffAgentUserRequest::create_response(NEW);
            resumed.answer(asked.request_id, more)
        } else {
            let result = Content::function_result("external", "Return to the initial agent.");
            resumed.answer(asked.request_id, result)
        };
        let events = streamed(resumed).await;
        assert_eq!(asks(&events), pair("initialAgent", "Request answered."));
        assert_eq!((first.calls(), special.calls()), (2, 2));
        let returning = received(&first, 1);
        assert_eq!(broken_pair(&returning), None);
        let users = returning.iter().filter(|one| one.role == Role::USER);
        let users: Vec<String> = users.map(Message::text).collect();
        let expected: &[&str] = if new_input {
            &[ORIGINAL, NEW]
        } else {
            &[ORIGINAL]
        };
        assert_eq!(users, expected);
        assert!(tools(&returning).contains(&"result:initial-handoff".to_owned()));
    }
}

#[tokio::test]
async fn handoffs_multi_turn_with_handoff_and_return_all_function_calls_have_matching_results_async()
 {
    let strict = |contents: Vec<Content>| {
        Reply::decide(move |request| {
            assert_eq!(broken_pair(request.messages.visible()), None);
            answer(contents.clone())
        })
    };
    let to = |target: &str, name: &str, n: usize| {
        strict(vec![hands(target, &format!("{name}_call_{n}"))])
    };
    let coordinator = FakeClient::new((1..=4).map(|n| to("specialist", "coord", n)));
    let specialist = FakeClient::new((1..=4).map(|n| {
        if n % 2 == 1 {
            to("coordinator", "spec", n)
        } else {
            strict(vec![Content::text(format!("specialist response {n}"))])
        }
    }));
    let builder = team([("coordinator", &coordinator), ("specialist", &specialist)]);
    let workflow = builder.build().unwrap();
    let events = streamed(workflow.run("turn 1".to_owned())).await;
    assert_eq!(asks(&events), pair("specialist", "specialist response 2"));
    let more = HandoffAgentUserRequest::create_response("turn 2");
    let id = question(&events).request_id;
    let events = streamed(workflow.resume().answer(id, more)).await;
    assert_eq!(asks(&events), pair("specialist", "specialist response 4"));
    assert_eq!((coordinator.calls(), specialist.calls()), (3, 4));
}
