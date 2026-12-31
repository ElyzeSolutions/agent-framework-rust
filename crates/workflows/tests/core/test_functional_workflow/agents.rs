//! Python: `TestAsAgent`, `TestAsAgentSignatureParity` and `TestFunctionalWorkflowAgentHITL`.

use agent_framework_core::types::{AgentResponse, Arguments, Content, ContentKind};
use agent_framework_core::{Agent, AgentExt as _};
use agent_framework_workflows::{DataType, FunctionWorkflow, WorkflowAgent};

use super::*;
use crate::helpers::soon;

type FunctionAgent = WorkflowAgent<FunctionWorkflow>;

fn agent(build: FunctionWorkflowBuilder) -> FunctionAgent {
    build.build().as_agent().build().unwrap()
}

/// Answers with `result: ` and the number.
fn result() -> FunctionWorkflowBuilder {
    flow(|number: i64, _| async move { Ok(format!("result: {number}")) })
}

async fn whole(agent: &FunctionAgent, input: &str) -> AgentResponse {
    soon(agent.run(input).into_future()).await.unwrap()
}

/// The one approval that the answer asks for.
fn approval(answer: &AgentResponse) -> Content {
    let contents = answer.messages.iter().flat_map(|one| &one.contents);
    let is_approval = |one: &&Content| matches!(one.kind, ContentKind::ApprovalRequest(_));
    let found: Vec<_> = contents.filter(is_approval).collect();
    assert_eq!(found.len(), 1);
    found[0].clone()
}

mod test_as_agent {
    use std::sync::atomic::AtomicBool;

    use agent_framework_core::types::AgentResponseUpdate;
    use futures_util::StreamExt as _;

    use super::*;

    #[tokio::test]
    async fn test_as_agent_returns_agent() {
        assert_eq!(agent(result()).info().name.as_deref(), Some("wf"));
    }

    #[tokio::test]
    async fn test_as_agent_custom_name() {
        let agent = result().build().as_agent().name("my_agent");
        let agent = agent.build().unwrap();
        assert_eq!(agent.info().name.as_deref(), Some("my_agent"));
    }

    #[tokio::test]
    async fn test_as_agent_run() {
        let agent = agent(only_step(add_one()));
        assert_eq!(whole(&agent, "10").await.text(), "11");
    }

    #[tokio::test]
    async fn test_as_agent_run_streaming() {
        let agent = agent(result());
        let mut stream = agent.run("10").stream();
        let mut updates: Vec<AgentResponseUpdate> = Vec::new();
        while let Some(update) = soon(stream.next()).await {
            updates.push(update.unwrap());
        }
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].text(), "result: 10");
        let answer = soon(stream.finish()).await.unwrap();
        assert_eq!(answer.messages.len(), 1);
    }

    #[tokio::test]
    async fn test_as_agent_stream_close_releases_workflow() {
        for consume in ["none", "first", "all"] {
            let agent = agent(result());
            let mut stream = agent.run("1").stream();
            if consume == "first" {
                let update = soon(stream.next()).await.unwrap().unwrap();
                assert_eq!(update.text(), "result: 1");
            }
            if consume == "all" {
                let answer = soon(stream.finish()).await.unwrap();
                assert_eq!(answer.text(), "result: 1");
            } else {
                drop(stream);
            }
            assert_eq!(whole(&agent, "2").await.text(), "result: 2");
            let mut next = agent.run("3").stream();
            // Nothing runs before the first read.
            let update = soon(next.next()).await.unwrap().unwrap();
            let error = soon(agent.run("4").into_future()).await.unwrap_err();
            assert!(error.to_string().contains("already running"), "{error}");
            assert_eq!(update.text(), "result: 3");
            soon(next.finish()).await.unwrap();
        }
    }

    /// Tells when it is dropped.
    struct Stopped(Arc<AtomicBool>);

    impl Drop for Stopped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    #[tokio::test]
    async fn test_as_agent_stream_failure_releases_workflow() {
        for cancel in [false, true] {
            let stopped = Arc::new(AtomicBool::new(false));
            let started = Arc::new(tokio::sync::Notify::new());
            let (own, start) = (Arc::clone(&stopped), Arc::clone(&started));
            let agent = agent(flow(move |number: i64, _| {
                let (stopped, started) = (Arc::clone(&own), Arc::clone(&start));
                async move {
                    if number == 1 {
                        let _guard = Stopped(stopped);
                        started.notify_one();
                        if cancel {
                            std::future::pending::<()>().await;
                        }
                        return Err("workflow failure".into());
                    }
                    Ok(format!("result: {number}"))
                }
            }));
            let mut stream = agent.run("1").stream();
            if cancel {
                tokio::select! {
                    biased;
                    _ = stream.next() => panic!("the workflow waits"),
                    () = soon(started.notified()) => {}
                }
                drop(stream);
            } else {
                let error = soon(stream.next()).await.unwrap().unwrap_err();
                assert!(error.to_string().contains("workflow failure"), "{error}");
            }
            assert!(stopped.load(Ordering::Relaxed));
            assert_eq!(whole(&agent, "2").await.text(), "result: 2");
        }
    }

    #[tokio::test]
    async fn test_as_agent_has_id_and_description() {
        let workflow = result().description("A test workflow").build();
        let agent = workflow.as_agent().name("my_agent").build().unwrap();
        assert_eq!(&*agent.info().id, "FunctionalWorkflowAgent_my_agent");
        let description = agent.info().description.as_deref();
        assert_eq!(description, Some("A test workflow"));
    }

    #[tokio::test]
    async fn test_as_agent_implements_supports_agent_run() {
        let agent: Arc<dyn Agent> = Arc::new(agent(result()));
        let answer = soon(agent.run("1").into_future()).await.unwrap();
        assert_eq!(answer.text(), "result: 1");
    }
}

mod test_as_agent_signature_parity {
    use agent_framework_core::{BoxFuture, ContextProvider, Turn};

    use super::*;

    fn upper() -> FunctionWorkflowBuilder {
        flow(|text: String, _| async move { Ok(text.to_uppercase()) })
    }

    #[tokio::test]
    async fn test_as_agent_accepts_description_override() {
        let workflow = upper().description("workflow level").build();
        let agent = workflow.as_agent().name("a").description("agent level");
        let agent = agent.build().unwrap();
        assert_eq!(agent.info().description.as_deref(), Some("agent level"));
    }

    struct Named;

    impl ContextProvider for Named {
        fn id(&self) -> &'static str {
            "named"
        }

        fn before_run<'a>(
            &'a self,
            _: &'a mut Turn,
        ) -> BoxFuture<'a, agent_framework_core::types::Result<()>> {
            Box::pin(std::future::ready(Ok(())))
        }
    }

    #[tokio::test]
    async fn test_as_agent_accepts_context_providers_kwarg() {
        let agent = upper().build().as_agent().provider(Named).build().unwrap();
        let ids: Vec<_> = agent.providers().iter().map(ContextProvider::id).collect();
        assert_eq!(ids, ["named"]);
    }

    #[tokio::test]
    async fn test_as_agent_description_defaults_to_workflow_description() {
        let agent = agent(upper().description("from workflow"));
        assert_eq!(agent.info().description.as_deref(), Some("from workflow"));
    }
}

mod test_functional_workflow_agent_hitl {
    use agent_framework_core::types::{Message, Role};
    use serde::{Deserialize, Serialize};
    use serde_json::{Value, json};

    use super::*;

    #[tokio::test]
    async fn test_request_info_surfaces_as_function_approval_request() {
        let agent = agent(flow(|text: String, run: RunContext| async move {
            let need = json!({"need": text});
            let answer: String = run.ask_with_id("rid-1", need).await?;
            Ok(format!("got:{answer}"))
        }));
        let answer = whole(&agent, "topic").await;
        assert_eq!(agent.workflow().open_requests()[0].request_id, "rid-1");
        approval(&answer);
    }

    #[derive(Clone, Serialize, Deserialize)]
    struct HandoffRequest {
        target_agent: String,
        reason: String,
    }

    impl WorkflowData for HandoffRequest {
        fn data_type() -> DataType {
            DataType::named("handoff_request")
        }
    }

    #[tokio::test]
    async fn test_request_info_dataclass_arguments_are_serialized_for_agent() {
        let agent = agent(flow(|text: String, run: RunContext| async move {
            let question = HandoffRequest {
                target_agent: text,
                reason: "overflow".into(),
            };
            let answer: String = run.ask_with_id("rid-1", question).await?;
            Ok(format!("got:{answer}"))
        }));
        let content = approval(&whole(&agent, "helper").await);
        let ContentKind::ApprovalRequest(request) = &content.kind else {
            unreachable!();
        };
        let call = request.function_call.as_function_call().unwrap();
        let Some(Arguments::Map(arguments)) = &call.arguments else {
            panic!("a map: {call:?}");
        };
        let data = json!({"target_agent": "helper", "reason": "overflow"});
        let expected = json!({"request_id": "rid-1", "data": data});
        assert_eq!(Value::from(arguments.clone()), expected);
    }

    #[tokio::test]
    async fn test_resume_via_agent_responses_kwarg() {
        let agent = agent(flow(|text: String, run: RunContext| async move {
            let answer: String = run.ask_with_id("rid-1", text).await?;
            Ok(format!("got:{answer}"))
        }));
        whole(&agent, "topic").await;
        let result = Content::function_result("rid-1", "answered");
        let input = vec![Message::new(Role::TOOL, vec![result])];
        let answer = soon(agent.run(input).into_future()).await.unwrap();
        assert_eq!(answer.text(), "got:answered");
    }
}
