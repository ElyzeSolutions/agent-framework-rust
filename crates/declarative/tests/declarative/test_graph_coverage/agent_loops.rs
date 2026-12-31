//! What an agent shows, and its loop with the outside.
#![expect(
    clippy::needless_pass_by_value,
    reason = "a test writes `json!` in place"
)]

mod test_agent_external_loop_coverage {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use agent_framework_core::types::ErrorKind;
    use agent_framework_declarative::{
        AgentExternalInputRequest, AgentExternalInputResponse, WorkflowFactory,
    };
    use agent_framework_testkit::tool;
    use serde_json::{Value, json};

    use crate::support::agents::Scripted;
    use crate::support::flow::{Flow, after};

    /// A workflow that calls the agent with these fields after these variables.
    fn flow(agent: &Arc<Scripted>, variables: Value, fields: Value) -> Flow {
        let mut action = json!({"kind": "InvokeAzureAgent", "agent": "TestAgent"});
        let own = action.as_object_mut().unwrap();
        own.extend(fields.as_object().unwrap().clone());
        let factory = WorkflowFactory::new().shared_agent("TestAgent", agent.shared());
        let actions = after(variables, json!([action]));
        Flow::with(factory, json!({"actions": actions}))
    }

    #[tokio::test]
    async fn test_agent_auto_send() {
        let cases = [
            (json!({}), true),
            (json!({"autoSend": true}), true),
            (json!({"autoSend": false}), false),
            (json!({"autoSend": null}), false),
            (json!({"autoSend": "=true"}), true),
            (json!({"autoSend": "=false"}), false),
            (json!({"autoSend": "=Local.send"}), false),
            (json!({"autoSend": "=Not(Local.send)"}), true),
            (json!({"autoSend": "=Blank()"}), false),
            (json!({"autoSend": "=Local.missing"}), false),
            (json!({"autoSend": "false"}), true),
        ];
        for (mut output, expected) in cases {
            let agent = Scripted::saying("hello");
            let shown = output.to_string();
            output["messages"] = "Local.messages".into();
            let fields =
                json!({"input": "question", "resultProperty": "Local.result", "output": output});
            let ran = flow(&agent, json!({"Local.send": false}), fields);
            let ran = ran.run(json!({})).await;
            assert_eq!(agent.requests().len(), 1);
            assert_eq!(
                ran.outputs(),
                vec!["hello"; usize::from(expected)],
                "{shown}"
            );
            assert_eq!(ran.get("Local.result"), "hello");
            assert_eq!(ran.get("Local.messages")[0]["text"], "hello");
            assert_eq!(ran.get("Conversation.messages")[1]["text"], "hello");
        }
    }

    #[tokio::test]
    async fn test_agent_auto_send_on_external_loop_resume() {
        for send in [false, true] {
            let agent = Scripted::saying("hello");
            // The answer turns the value round, so an old value of the first round would show.
            let shown = "=(Local.userInput = \"continue\") <> Local.send";
            let fields = json!({
                "input": {"externalLoop": {"when": "=true"}},
                "output": {"property": "Local.result", "autoSend": shown},
            });
            let flow = flow(&agent, json!({"Local.send": send}), fields);
            let ran = flow.run(json!({})).await;
            assert_eq!(ran.outputs(), vec!["hello"; usize::from(send)]);
            let question = ran.requests::<AgentExternalInputRequest>().remove(0);
            let answer = AgentExternalInputResponse::text("continue");
            let ran = flow.answer(&question.request_id, answer).await;
            assert_eq!(agent.requests().len(), 2);
            assert_eq!(ran.outputs(), vec!["hello"; usize::from(!send)]);
            assert_eq!(ran.get("Local.result"), "hello");
        }
    }

    #[tokio::test]
    async fn test_agent_auto_send_error_on_external_loop_resume() {
        let agent = Scripted::saying("hello");
        let shown = "=If(Local.userInput = \"continue\", Local.record + 1 > 0, true)";
        let fields = json!({
            "input": {"externalLoop": {"when": "=true"}},
            "output": {"autoSend": shown},
        });
        let variables = json!({"Local.record": {"unexpected": "record"}});
        let flow = flow(&agent, variables, fields);
        let ran = flow.run(json!({})).await;
        assert_eq!(ran.outputs(), ["hello"]);
        let question = ran.requests::<AgentExternalInputRequest>().remove(0);
        let answer = AgentExternalInputResponse::text("continue");
        assert!(flow.try_answer(&question.request_id, answer).await.is_err());
        assert_eq!(agent.requests().len(), 1);
    }

    #[tokio::test]
    async fn test_auto_send_evaluation_error_prevents_invocation() {
        for kind in ["InvokeFunctionTool", "InvokeAzureAgent"] {
            let calls = Arc::new(AtomicUsize::new(0));
            let counter = Arc::clone(&calls);
            let echo = tool("echo", &[], move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
                "hello".to_owned()
            });
            let agent = Scripted::saying("hello");
            let factory = WorkflowFactory::new()
                .shared_agent("TestAgent", agent.shared())
                .tool("echo", echo);
            let action = |shown: &str| {
                let output = json!({"autoSend": shown});
                json!({"actions": [{"kind": kind, "agent": "TestAgent", "functionName": "echo", "output": output}]})
            };
            // A formula that cannot be read stops the build, and one that fails stops the run.
            assert!(factory.workflow_from_value(&action("=1 +").into()).is_err());
            let flow = Flow::with(factory, action("=1 / 0 > 1"));
            assert!(flow.try_run(json!({})).await.is_err());
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            assert!(agent.requests().is_empty());
        }
    }

    #[tokio::test]
    async fn test_agent_executor_with_external_loop() {
        let agent = Scripted::saying("Need more info");
        let variables = json!({"Local.input": "User query", "Local.needsMore": true});
        let fields = json!({"input": {"externalLoop": {"when": "=Local.needsMore"}}});
        let ran = flow(&agent, variables, fields).run(json!({})).await;
        let questions = ran.requests::<AgentExternalInputRequest>();
        assert_eq!(questions.len(), 1);
        assert_eq!(questions[0].agent_name, "TestAgent");
        assert_eq!(questions[0].agent_response, "Need more info");
    }

    #[tokio::test]
    async fn test_agent_executor_agent_error_handling() {
        let agent = Scripted::failing("Agent failed");
        let fields = json!({"resultProperty": "Local.result"});
        let flow = flow(&agent, json!({"Local.input": "Query"}), fields);
        let error = flow.try_run(json!({})).await.err().unwrap();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidResponse);
        assert!(error.to_string().contains("TestAgent"), "{error}");
        assert!(error.to_string().contains("Agent failed"), "{error}");
    }

    #[tokio::test]
    async fn test_agent_executor_string_result() {
        let agent = Scripted::saying("Direct string response");
        let fields = json!({"resultProperty": "Local.result", "output": {"autoSend": true}});
        let ran = flow(&agent, json!({"Local.input": "Query"}), fields);
        let ran = ran.run(json!({})).await;
        assert_eq!(ran.outputs(), ["Direct string response"]);
        assert_eq!(ran.get("Local.result"), "Direct string response");
    }
}

mod test_agent_executor_external_loop {
    use std::sync::Arc;

    use agent_framework_core::types::{ErrorKind, Result};
    use agent_framework_declarative::{
        AgentExternalInputRequest, AgentExternalInputResponse, WorkflowFactory,
    };
    use agent_framework_testkit::in_time;
    use agent_framework_workflows::{
        CheckpointStorage as _, InMemoryCheckpointStorage, WorkflowResult,
    };
    use serde_json::{Value, json};

    use crate::support::agents::Scripted;
    use crate::support::flow::{Flow, Ran, STATE};

    const LOOPS: &str = "_external_loop_state:";

    fn definition() -> Value {
        json!({"name": "loop", "actions": [
            {"kind": "InvokeAzureAgent", "agent": "TestAgent", "input": {"externalLoop": {"when": true}}},
            {"kind": "SendActivity", "activity": "after"},
        ]})
    }

    fn question(ran: &Ran) -> AgentExternalInputRequest {
        ran.requests().remove(0)
    }

    fn loops(ran: &Ran) -> Vec<&str> {
        let keys = ran.keys.iter();
        keys.filter_map(|key| key.strip_prefix(LOOPS)).collect()
    }

    /// Waits in the loop, and goes on in a new process with this factory after a change of the saved state.
    async fn restart(factory: WorkflowFactory, forget: bool) -> Result<WorkflowResult> {
        let agent = Scripted::saying("Hello");
        let first = WorkflowFactory::new().shared_agent("TestAgent", agent.shared());
        let flow = Flow::with(first, definition());
        let id = question(&flow.run(json!({})).await).request_id;
        let mut saved = flow.storage.latest("loop").await?.unwrap();
        if forget {
            saved
                .state
                .retain(|key, _| key == STATE || !key.starts_with(LOOPS));
        }
        saved.checkpoint_id = "changed".into();
        flow.storage.save(&saved).await?;
        let second = Flow::with(factory, definition());
        let run = second.workflow.resume().checkpoint("changed");
        let run = run.storage(Arc::<InMemoryCheckpointStorage>::clone(&flow.storage));
        let answer = AgentExternalInputResponse::text("hi there");
        in_time(run.answer(&id, answer).into_future()).await
    }

    /// Two agents one after the other. Each asks until the user writes `done`.
    fn two(order: [&str; 2]) -> (Flow, Vec<Arc<Scripted>>) {
        let mut factory = WorkflowFactory::new();
        let (mut actions, mut agents) = (Vec::new(), Vec::new());
        for name in order {
            let agent = Scripted::saying(&format!("{name}-out"));
            factory = factory.shared_agent(name, agent.shared());
            agents.push(agent);
            actions.push(json!({
                "kind": "InvokeAzureAgent",
                "agent": name,
                "conversationId": format!("conv-{name}"),
                "input": {"externalLoop": {"when": "=Local.userInput <> \"done\""}},
            }));
        }
        (Flow::with(factory, json!({"actions": actions})), agents)
    }

    fn texts(ran: &Ran, name: &str) -> Vec<String> {
        let messages = &ran.get("System.conversations")[format!("conv-{name}")]["messages"];
        let messages = messages.as_array().into_iter().flatten();
        messages
            .map(|one| one["text"].as_str().unwrap().to_owned())
            .collect()
    }

    #[tokio::test]
    async fn test_handle_external_input_response_no_state() {
        let agent = Scripted::saying("again");
        let factory = WorkflowFactory::new().shared_agent("TestAgent", agent.shared());
        let result = restart(factory, true).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["after"]);
        assert!(agent.requests().is_empty());
    }

    #[tokio::test]
    async fn test_handle_external_input_response_agent_not_found() {
        let error = restart(WorkflowFactory::new(), false).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
        assert!(error.to_string().contains("TestAgent"), "{error}");
        assert!(error.to_string().contains("not found"), "{error}");
    }

    #[tokio::test]
    async fn test_concurrent_external_loops_resume_own_continuation() {
        for order in [["A", "B"], ["B", "A"]] {
            let (flow, agents) = two(order);
            let mut ran = flow.run(json!({})).await;
            for (at, name) in order.into_iter().enumerate() {
                let first = question(&ran);
                assert_eq!(first.agent_name, name);
                assert_eq!(loops(&ran), [first.request_id.as_str()]);
                let reply = AgentExternalInputResponse::text(format!("reply-{name}"));
                ran = flow.answer(&first.request_id, reply).await;
                assert_eq!(agents[at].requests().len(), 2);
                assert_eq!(ran.outputs(), [format!("{name}-out")]);
                let next = question(&ran);
                assert_eq!(next.agent_name, name);
                assert_ne!(next.request_id, first.request_id);
                assert_eq!(loops(&ran), [next.request_id.as_str()]);
                let reply = format!("reply-{name}");
                for one in order {
                    assert_eq!(texts(&ran, one).contains(&reply), one == name);
                }
                ran = flow
                    .answer(&next.request_id, AgentExternalInputResponse::text("done"))
                    .await;
                assert_eq!(agents[at].requests().len(), 2);
                if at == 0 {
                    // `done` is still the last input, so the second agent needs a new one.
                    break;
                }
            }
        }
    }

    #[tokio::test]
    async fn test_external_loop_exit_cleans_up_only_own_continuation() {
        let (flow, agents) = two(["A", "B"]);
        let first = question(&flow.run(json!({})).await);
        let done = AgentExternalInputResponse::text("done");
        let ran = flow.answer(&first.request_id, done).await;
        // A does not run again, and nothing of its loop is left.
        assert_eq!(agents[0].requests().len(), 1);
        assert_eq!(agents[1].requests().len(), 1);
        assert!(!loops(&ran).contains(&first.request_id.as_str()));
    }
}
