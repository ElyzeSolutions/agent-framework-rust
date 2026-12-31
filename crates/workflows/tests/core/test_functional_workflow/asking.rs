//! Questions of the function itself.

use agent_framework_core::types::{Content, ErrorKind};
use agent_framework_workflows::{
    DataType, FunctionWorkflow, FunctionWorkflowBuilder, RunContext, RunState, WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{fails, flow, is_paused, saved, stored};
use crate::logs::logs_during;

/// Asks for a text with the id `req1`.
fn review() -> FunctionWorkflowBuilder {
    flow(|draft: String, run: RunContext| async move {
        let feedback: String = run.ask_with_id("req1", json!({"draft": draft})).await?;
        Ok(format!("Final: {feedback}"))
    })
}

/// Asks for two texts, one after the other.
fn two_questions() -> FunctionWorkflowBuilder {
    flow(|_: String, run: RunContext| async move {
        let first: String = run.ask_with_id("r1", "step1".to_owned()).await?;
        let second: String = run.ask_with_id("r2", "step2".to_owned()).await?;
        Ok(format!("{first}+{second}"))
    })
}

fn text(text: &str) -> String {
    text.to_owned()
}

mod test_hitl {
    use super::*;

    #[tokio::test]
    async fn test_workflow_definition_builds_isolated_pending_continuations() {
        let definition = flow(|doc: String, run: RunContext| async move {
            let feedback: String = run.ask(doc.clone()).await?;
            Ok(format!("{doc}:{feedback}"))
        });
        let (one, other) = (definition.clone().build(), definition.build());
        let paused = one.run(text("caller-a")).await.unwrap();
        let id = &paused.requests()[0].request_id;
        let result = other.resume().answer(id, text("caller-b-response")).await;
        let reason = "no pending request_info events";
        fails(result, ErrorKind::InvalidValue, reason);
        let result = one.resume().answer(id, text("caller-a-response")).await;
        let outputs = result.unwrap().outputs::<String>();
        assert_eq!(outputs, ["caller-a:caller-a-response"]);
    }

    #[tokio::test]
    async fn test_build_does_not_inherit_checkpoint_storage_by_default() {
        let result = review().build().resume().checkpoint("missing").await;
        fails(result, ErrorKind::InvalidValue, "provide a storage");
    }

    #[tokio::test]
    async fn test_build_accepts_tenant_scoped_checkpoint_storage() {
        let (workflow, storage) = stored(review());
        workflow.run(text("caller")).await.unwrap();
        assert_eq!(saved(&storage).await.len(), 1);
    }

    #[tokio::test]
    async fn test_request_info_interrupts() {
        let result = review().build().run(text("my doc")).await.unwrap();
        is_paused(&result);
        assert_eq!(result.requests().len(), 1);
        assert_eq!(result.requests()[0].request_id, "req1");
        let states = [
            RunState::InProgress,
            RunState::InProgressPendingRequests,
            RunState::IdleWithPendingRequests,
        ];
        assert_eq!(result.states(), states);
    }

    #[tokio::test]
    async fn test_request_info_resume() {
        let workflow = review().build();
        is_paused(&workflow.run(text("my doc")).await.unwrap());
        assert_eq!(workflow.open_requests()[0].request_id, "req1");
        let run = workflow.resume().answer("req1", text("Looks great!"));
        let result = run.await.unwrap();
        assert_eq!(result.outputs::<String>(), ["Final: Looks great!"]);
        assert_eq!(result.final_state(), Some(RunState::Idle));
        assert_eq!(workflow.open_requests(), []);
    }

    #[tokio::test]
    async fn test_request_info_resume_rejects_response_type_mismatch() {
        let workflow = flow(|_: String, run: RunContext| async move {
            run.ask_with_id::<_, i64>("typed", text("number")).await
        });
        let workflow = workflow.build();
        workflow.run(text("input")).await.unwrap();
        let reason = "Response type mismatch for request ID typed";
        let result = workflow.resume().answer("typed", text("no")).await;
        fails(result, ErrorKind::InvalidValue, reason);
        // Plain JSON can be read only in the function.
        let result = workflow.resume().answer("typed", json!("no")).await;
        fails(result, ErrorKind::InvalidValue, reason);
        // A wrong answer does not lose the question.
        let result = workflow.resume().answer("typed", 7_i64).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [7]);
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct Decision {
        approved: bool,
    }

    impl WorkflowData for Decision {
        fn data_type() -> DataType {
            DataType::named("decision")
        }
    }

    #[tokio::test]
    async fn test_request_info_resume_coerces_json_like_response() {
        let workflow = flow(|_: String, run: RunContext| async move {
            let decision: Decision = run.ask_with_id("decision", text("decision")).await?;
            Ok(decision.approved)
        });
        let workflow = workflow.build();
        workflow.run(text("input")).await.unwrap();
        let run = workflow.resume();
        let result = run.answer("decision", json!({"approved": true})).await;
        assert_eq!(result.unwrap().outputs::<bool>(), [true]);
    }

    #[tokio::test]
    async fn test_request_info_resume_converts_text_to_content() {
        let workflow = flow(|_: String, run: RunContext| async move {
            run.ask_with_id::<_, Content>("content", text("message"))
                .await
        });
        let workflow = workflow.build();
        workflow.run(text("input")).await.unwrap();
        let result = workflow.resume().answer("content", text("hello")).await;
        let answers = result.unwrap().outputs::<Content>();
        assert_eq!(answers[0].as_text(), Some("hello"));
    }

    #[tokio::test]
    async fn test_fresh_message_while_pending_requests_warns() {
        let workflow = review().build();
        workflow.run(text("my doc")).await.unwrap();
        let run = async { workflow.run(text("another doc")).await };
        let (_, logs) = logs_during(run).await;
        let warned = logs.iter().any(|line| {
            line.contains("request_info event(s) are still pending")
                && line.contains("a fresh message")
        });
        assert!(warned, "{logs:?}");
    }

    #[tokio::test]
    async fn test_responses_while_pending_requests_does_not_warn() {
        let workflow = review().build();
        workflow.run(text("my doc")).await.unwrap();
        let run = async { workflow.resume().answer("req1", text("Looks great!")).await };
        let (result, logs) = logs_during(run).await;
        assert_eq!(result.unwrap().final_state(), Some(RunState::Idle));
        assert!(!logs.iter().any(|line| line.contains("still pending")));
    }

    #[tokio::test]
    async fn test_multiple_sequential_interrupts() {
        let workflow = two_questions().build();
        let result = workflow.run(text("start")).await.unwrap();
        assert_eq!(result.requests()[0].request_id, "r1");
        let run = workflow.resume().answer("r1", text("A"));
        let result = run.await.unwrap();
        assert_eq!(result.requests().len(), 1);
        assert_eq!(result.requests()[0].request_id, "r2");
        // The first answer can come again, as Python needs it.
        let run = workflow.resume().answer("r1", text("A"));
        let result = run.answer("r2", text("B")).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["A+B"]);
    }

    #[tokio::test]
    async fn test_request_info_auto_generates_id() {
        let workflow = flow(|_: i64, run: RunContext| async move {
            run.ask::<_, String>(text("need data")).await
        });
        let result = workflow.build().run(1_i64).await.unwrap();
        assert_eq!(result.requests().len(), 1);
        assert_eq!(result.requests()[0].request_id, "auto::0");
    }
}

mod test_none_response_handling {
    use super::*;

    #[tokio::test]
    async fn test_none_response_is_returned() {
        let workflow = flow(|_: i64, run: RunContext| async move {
            let answer: Option<String> = run.ask_with_id("r1", text("need data")).await?;
            Ok(format!("value={answer:?}"))
        });
        let workflow = workflow.build();
        workflow.run(1_i64).await.unwrap();
        let result = workflow.resume().answer("r1", None::<String>).await;
        assert_eq!(result.unwrap().outputs::<String>(), ["value=None"]);
    }
}

mod test_deterministic_auto_request_id {
    use super::super::times;
    use super::*;
    use agent_framework_workflows::Step;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn asks_twice() -> FunctionWorkflow {
        let workflow = flow(|_: i64, run: RunContext| async move {
            let first: String = run.ask(text("first")).await?;
            let second: String = run.ask(text("second")).await?;
            Ok(format!("{first}/{second}"))
        });
        workflow.build()
    }

    #[tokio::test]
    async fn test_auto_request_id_roundtrips_on_resume() {
        let workflow = asks_twice();
        let paused = workflow.run(1_i64).await.unwrap();
        let id = paused.requests()[0].request_id.clone();
        let paused = workflow.resume().answer(id, text("A")).await.unwrap();
        let id = paused.requests()[0].request_id.clone();
        let result = workflow.resume().answer(id, text("hello")).await.unwrap();
        assert_eq!(result.final_state(), Some(RunState::Idle));
        assert_eq!(result.outputs::<String>(), ["A/hello"]);
    }

    #[tokio::test]
    async fn test_multiple_auto_ids_are_distinct_and_stable() {
        let workflow = asks_twice();
        let paused = workflow.run(1_i64).await.unwrap();
        let first = paused.requests()[0].request_id.clone();
        let run = workflow.resume().answer(&first, text("A"));
        let paused = run.await.unwrap();
        let second = paused.requests()[0].request_id.clone();
        assert_ne!(first, second);
        let run = workflow.resume().answer(first, text("A"));
        let result = run.answer(second, text("B")).await.unwrap();
        assert_eq!(result.outputs::<String>(), ["A/B"]);
    }

    #[tokio::test]
    async fn test_cached_step_advances_auto_request_id_counter() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let first = Step::new("first_review", move |number: i64, run: RunContext| {
            counter.fetch_add(1, Ordering::Relaxed);
            async move {
                run.ask::<_, String>(json!({"step": "first", "value": number}))
                    .await
            }
        });
        let workflow = flow(move |number: i64, run| {
            let first = first.clone();
            async move {
                let second =
                    Step::new("second_review", |number: i64, run: RunContext| async move {
                        run.ask::<_, String>(json!({"step": "second", "value": number}))
                            .await
                    });
                let first = run.step(&first, number).await?;
                let second = run.step(&second, number).await?;
                Ok(format!("{first}/{second}"))
            }
        });
        let workflow = workflow.build();
        let paused = workflow.run(1_i64).await.unwrap();
        assert_eq!(paused.requests()[0].request_id, "auto::0");
        let run = workflow.resume().answer("auto::0", text("A"));
        let paused = run.await.unwrap();
        assert_eq!(paused.requests()[0].request_id, "auto::1");
        let before = times(&calls);
        let result = workflow.resume().answer("auto::1", text("B")).await;
        assert_eq!(result.unwrap().outputs::<String>(), ["A/B"]);
        assert_eq!(times(&calls), before);
    }
}

mod test_pending_requests_pruned {
    use super::*;
    use agent_framework_workflows::CheckpointStorage as _;

    #[tokio::test]
    async fn test_final_checkpoint_no_longer_claims_resolved_requests_pending() {
        let (workflow, storage) = stored(two_questions());
        workflow.run(text("start")).await.unwrap();
        workflow.resume().answer("r1", text("A")).await.unwrap();
        let run = workflow.resume().answer("r2", text("B"));
        assert_eq!(run.await.unwrap().final_state(), Some(RunState::Idle));
        let open = storage.list("wf").await.unwrap();
        let open: Vec<Vec<String>> = open
            .into_iter()
            .map(|one| one.pending_request_info_events.into_keys().collect())
            .collect();
        assert_eq!(open, [vec![text("r1")], vec![text("r2")], vec![]]);
    }
}

mod test_stale_responses_rejected {
    use super::*;

    #[tokio::test]
    async fn test_responses_after_clean_completion_raise() {
        let workflow = flow(|number: i64, _| async move { Ok(number * 2) }).build();
        workflow.run(5_i64).await.unwrap();
        let result = workflow.resume().answer("stale", text("x")).await;
        fails(result, ErrorKind::InvalidValue, "no pending request_info");
    }

    #[tokio::test]
    async fn test_responses_mismatched_key_raises() {
        let workflow = review().build();
        workflow.run(text("x")).await.unwrap();
        let run = workflow.resume().answer("definitely_not_req1", text("x"));
        fails(run.await, ErrorKind::InvalidValue, "do not answer");
    }
}

mod test_workflow_interrupted_is_base_exception {
    use super::*;

    /// The function cannot see that it ends with a question: neither as a value nor as an error.
    #[tokio::test]
    async fn test_except_exception_does_not_catch_interrupt() {
        let workflow = flow(|_: String, run: RunContext| async move {
            let answer = run
                .ask_with_id::<_, String>("r1", text("need review"))
                .await;
            Ok(answer.unwrap_or_else(|_| text("caught!")))
        });
        let result = workflow.build().run(text("data")).await.unwrap();
        is_paused(&result);
    }
}
