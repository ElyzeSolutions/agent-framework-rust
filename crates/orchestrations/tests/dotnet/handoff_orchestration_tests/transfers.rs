//! Who answers.

use agent_framework_core::Tool;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, FunctionResult};
use agent_framework_orchestrations::{HandoffAgentUserRequest, HandoffBuilder};
use agent_framework_testkit::{FakeClient, answer, say, tool};
use agent_framework_workflows::{CheckpointStorage as _, InMemoryCheckpointStorage, WorkflowEvent};
use serde_json::json;
use std::sync::Arc;

use crate::common::{done, outputs, pairs, streamed};
use crate::handoff::{agent, asks, built, gives, pair, question, received, run, team, texts};

fn client(text: &str) -> FakeClient {
    FakeClient::new([say(text)])
}

#[tokio::test]
async fn handoffs_use_delegated_instructions_and_honor_response_event_options_async() {
    const HANDOFF: &str = "Use a handoff tool when appropriate.";
    const TARGET: &str = "Answer questions about shipping";
    for (explicit, emits_updates) in [(false, false), (true, true)] {
        let first = client("Coordinator response");
        let coordinator = agent(&first, "coordinator");
        let shipping = built(&client(""), "shipping").description(TARGET);
        let shipping = shipping.build().unwrap();
        let builder = HandoffBuilder::new([&coordinator, &shipping]).start_agent(&coordinator);
        let mut builder = builder.handoff_instructions(HANDOFF);
        if explicit {
            builder = builder.handoff(&coordinator, [&shipping]);
        }
        let start = builder.build().unwrap().run("Hello".to_owned());
        let events = if emits_updates {
            streamed(start).await
        } else {
            done(start).await.events().to_vec()
        };
        let options = &first.requests()[0].options;
        assert_eq!(options.instructions, Some(HANDOFF.into()));
        assert_eq!(options.tools.len(), 1);
        assert_eq!(options.tools[0].spec().description, TARGET);
        let said = events.iter().filter_map(|event| match event {
            WorkflowEvent::Output { data, .. } => Some(data),
            _ => None,
        });
        for data in said {
            assert_eq!(data.is::<AgentResponseUpdate>(), emits_updates);
            assert_eq!(data.is::<AgentResponse>(), !emits_updates);
        }
        let expected = pairs(&[("coordinator", "Coordinator response")]);
        assert_eq!(outputs(&events), expected);
    }
}

#[test]
fn build_handoffs_with_name_and_description_sets_workflow_metadata() {
    let builder = team([("agent", &client(""))]).name("handoff-workflow");
    let workflow = builder.description("A handoff workflow").build().unwrap();
    assert_eq!(workflow.name(), "handoff-workflow");
    assert_eq!(workflow.description(), Some("A handoff workflow"));
}

#[tokio::test]
async fn handoffs_no_transfers_response_served_by_original_agent_async() {
    let (first, second) = (client("Hello from agent1"), client("never"));
    let builder = team([("agent1", &first), ("agent2", &second)]);
    let events = run(&builder, "abc").await;
    assert_eq!(asks(&events), pair("agent1", "Hello from agent1"));
    assert_eq!(texts(&received(&first, 0)), ["abc"]);
    assert_eq!(second.calls(), 0);
}

#[tokio::test]
async fn handoffs_one_transfer_response_served_by_second_agent_async() {
    let first = FakeClient::new([gives("nextAgent", "call1")]);
    let second = client("Hello from agent2");
    let builder = team([("initialAgent", &first), ("nextAgent", &second)]);
    let events = run(&builder, "abc").await;
    assert_eq!(asks(&events), pair("nextAgent", "Hello from agent2"));
    let said = outputs(&events);
    assert_eq!(
        said.last().unwrap(),
        &pair("nextAgent", "Hello from agent2")
    );
    assert!(said.iter().any(|(who, _)| who == "initialAgent"));
}

/// Three agents, and the second one uses a tool that somebody outside must answer.
async fn second_agent_asks(tool: Tool, reply: impl Fn(Content) -> Content) {
    let first = FakeClient::new([gives("secondAgent", "call1")]);
    let call = Content::function_call("call2first", "SomeOtherFunction", "{}");
    let second = FakeClient::new([answer(vec![call]).into(), gives("thirdAgent", "call2")]);
    let third = client("Hello from agent3");
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let two = built(&second, "secondAgent").tools([tool]).build().unwrap();
    let one = agent(&first, "initialAgent");
    let builder = HandoffBuilder::new([&one, &two, &agent(&third, "thirdAgent")]);
    let shared: Arc<InMemoryCheckpointStorage> = Arc::clone(&storage);
    let builder = builder.start_agent(&one).checkpoints(shared);
    let asked = question(&run(&builder, "abc").await);
    assert_eq!(&*asked.source_executor_id, "secondAgent");
    assert_eq!(third.calls(), 0);

    // Another process goes on.
    let saved = storage.latest("Handoff").await.unwrap().unwrap();
    let resumed = builder.build().unwrap().resume();
    let content: Content = asked.data.get().unwrap();
    let resumed = resumed.checkpoint(saved.checkpoint_id);
    let events = streamed(resumed.answer(asked.request_id, reply(content))).await;
    assert_eq!(asks(&events), pair("thirdAgent", "Hello from agent3"));
    assert_eq!((first.calls(), second.calls()), (1, 2));
    // The third agent hears the person, and nothing about tools.
    assert_eq!(texts(&received(&third, 0)), ["abc"]);
}

#[tokio::test]
async fn handoffs_two_transfers_second_agent_user_approval_response_served_by_third_agent_async() {
    let other = tool("SomeOtherFunction", &[], |_| "true".to_owned()).needs_approval();
    let check = |question: Content| {
        let request = question.as_approval_request().unwrap();
        let call = request.function_call.as_function_call().unwrap();
        assert_eq!(call.call_id, "call2first");
        question.to_approval_response(false).unwrap()
    };
    second_agent_asks(other.clone(), check).await;
    assert_eq!(other.call_count(), 0);
}

#[tokio::test]
async fn handoffs_two_transfers_second_agent_tool_call_response_served_by_third_agent_async() {
    let schema = json!({"type": "object", "properties": {}});
    let other = Tool::declaration("SomeOtherFunction", "Another function", schema);
    let reply = |question: Content| {
        let call = question.as_function_call().unwrap();
        assert_eq!(
            (&*call.call_id, &*call.name),
            ("call2first", "SomeOtherFunction")
        );
        FunctionResult::new(&call.call_id, vec!["true".into()]).into()
    };
    second_agent_asks(other, reply).await;
}

#[tokio::test]
async fn handoffs_return_to_previous_enabled_after_handoff_back_to_coordinator_next_turn_routes_via_coordinator_async()
 {
    let coordinator = FakeClient::new([
        gives("specialist", "call1"),
        say("coordinator responded").into(),
        say("coordinator responded").into(),
    ]);
    let specialist = FakeClient::new([gives("coordinator", "call2")]);
    let builder = team([("coordinator", &coordinator), ("specialist", &specialist)]);
    let workflow = builder.return_to_previous(true).build().unwrap();
    let events = streamed(workflow.run("book an appointment".to_owned())).await;
    assert_eq!((coordinator.calls(), specialist.calls()), (2, 1));
    let more = HandoffAgentUserRequest::create_response("never mind");
    let id = question(&events).request_id;
    streamed(workflow.resume().answer(id, more)).await;
    assert_eq!((coordinator.calls(), specialist.calls()), (3, 1));
}

#[tokio::test]
async fn handoffs_default_handoffs_all_agents_can_hand_off_to_all_others_async() {
    let first = FakeClient::new([gives("agentB", "call1")]);
    let (second, third) = (client("B responded"), client("C responded"));
    let agents = [("agentA", &first), ("agentB", &second), ("agentC", &third)];
    let events = run(&team(agents), "hi").await;
    assert_eq!(asks(&events), pair("agentB", "B responded"));
    for (client, others) in [
        (&first, ["agentB", "agentC"]),
        (&second, ["agentA", "agentC"]),
    ] {
        let options = &client.requests()[0].options;
        let names: Vec<_> = options.tools.iter().map(Tool::name).collect();
        assert_eq!(names, others.map(|one| format!("handoff_to_{one}")));
    }
}

#[tokio::test]
async fn handoffs_default_handoffs_only_applies_when_no_explicit_handoffs_async() {
    let first = FakeClient::new([gives("agentB", "call1")]);
    let (second, third) = (client("B responded"), client("C responded"));
    let agents = [("agentA", &first), ("agentB", &second), ("agentC", &third)];
    let events = run(&team(agents).handoff("agentA", ["agentB"]), "hi").await;
    assert_eq!(asks(&events), pair("agentB", "B responded"));
    let tools = |client: &FakeClient| client.requests()[0].options.tools.len();
    assert_eq!((tools(&first), tools(&second)), (1, 0));
}
