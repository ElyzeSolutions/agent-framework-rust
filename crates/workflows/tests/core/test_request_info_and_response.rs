//! Python: `core/tests/workflow/test_request_info_and_response.py`.

#![expect(
    clippy::module_inception,
    reason = "the Python class has the name of its file"
)]

use agent_framework_workflows::{Context, DataType, Executor, Memory, RequestInfo, WorkflowData};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserApproval {
    pub prompt: String,
    pub context: String,
}

impl WorkflowData for UserApproval {
    fn data_type() -> DataType {
        DataType::named("user_approval_request")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Calculation {
    pub operation: String,
    pub operands: Vec<f64>,
}

impl WorkflowData for Calculation {
    fn data_type() -> DataType {
        DataType::named("calculation_request")
    }
}

/// Asks for an approval. The memory holds the result.
pub fn approval_executor(result: &Memory<String>) -> Executor {
    let result = result.clone();
    let build = Executor::builder("approval_executor");
    let build = build.on(|message: String, ctx: Context| async move {
        ctx.ask::<_, bool>(UserApproval {
            prompt: format!("Please approve the operation: {message}"),
            context: "This is a critical operation that requires human approval.".into(),
        });
        Ok(())
    });
    let build = build.on_answer(
        move |question: UserApproval, yes: bool, ctx: Context<String>| {
            let result = result.clone();
            async move {
                if yes {
                    result.set(format!("Operation approved: {}", question.prompt));
                    ctx.send(format!("APPROVED: {}", question.context));
                } else {
                    result.set("Operation denied by user".into());
                    ctx.send("DENIED: Operation was not approved".into());
                }
                Ok(())
            }
        },
    );
    build.build().unwrap()
}

/// Asks two questions of different types. The memory holds the answers.
pub fn multi_executor(answers: &Memory<Vec<String>>) -> Executor {
    let (approvals, results) = (answers.clone(), answers.clone());
    let build = Executor::builder("multi_executor").on(|_: String, ctx: Context| async move {
        ctx.ask::<_, bool>(UserApproval {
            prompt: "Approve batch operation".into(),
            context: "Multiple operations will be performed".into(),
        });
        ctx.ask::<_, f64>(Calculation {
            operation: "multiply".into(),
            operands: vec![10.0, 5.0],
        });
        Ok(())
    });
    let build = build.on_answer(move |_: UserApproval, yes: bool, _: Context| {
        approvals.with(|all| all.push(format!("approval {yes}")));
        async { Ok(()) }
    });
    let build = build.on_answer(move |_: Calculation, result: f64, _: Context| {
        results.with(|all| all.push(format!("calculation {result}")));
        async { Ok(()) }
    });
    build.build().unwrap()
}

/// The request with a question of this type.
pub fn find<'a, T: WorkflowData>(requests: &[&'a RequestInfo]) -> (&'a str, T) {
    let mut found = requests
        .iter()
        .filter_map(|one| Some((&*one.request_id, one.data.get::<T>()?)));
    found.next().unwrap()
}

mod test_request_info_and_response {
    use agent_framework_workflows::{Context, Executor, Memory, RunState, WorkflowResult};

    use super::{Calculation, UserApproval, approval_executor, find, multi_executor};
    use crate::helpers::{read, states};
    use crate::test_workflow::only;

    fn is_idle(result: &WorkflowResult) {
        assert_eq!(result.final_state(), Some(RunState::Idle));
    }

    /// Asks for the approval, answers, and gives the result of the executor.
    async fn decide(message: &str, yes: bool) -> String {
        let result = Memory::default();
        let workflow = only(&approval_executor(&result));
        let asked = workflow.run(message.to_owned()).await.unwrap();
        let (id, question) = find::<UserApproval>(&asked.requests());
        let wanted = format!("Please approve the operation: {message}");
        assert_eq!(question.prompt, wanted);
        is_idle(&workflow.resume().answer(id, yes).await.unwrap());
        result.get()
    }

    #[tokio::test]
    async fn test_approval_workflow() {
        let wanted = "Operation approved: Please approve the operation: test operation";
        assert_eq!(decide("test operation", true).await, wanted);
    }

    #[tokio::test]
    async fn test_denied_approval_workflow() {
        let result = decide("sensitive operation", false).await;
        assert_eq!(result, "Operation denied by user");
    }

    /// Asks the outside for the result of a calculation.
    fn calculator(done: &Memory<Vec<(Calculation, f64)>>) -> Executor {
        let done = done.clone();
        let build = Executor::builder("calc_executor");
        let build = build.on(|message: String, ctx: Context<String>| async move {
            let mut words = message.split_whitespace();
            let operation = words.next().unwrap_or_default().to_owned();
            match words.map(str::parse).collect::<Result<Vec<f64>, _>>() {
                Ok(operands) if operands.len() > 1 => {
                    let question = Calculation {
                        operation,
                        operands,
                    };
                    ctx.ask::<_, f64>(question);
                }
                _ => ctx.send("Invalid calculation format".into()),
            }
            Ok(())
        });
        let build = build.on_answer(move |question: Calculation, result: f64, _: Context| {
            done.with(|all| all.push((question, result)));
            async { Ok(()) }
        });
        build.build().unwrap()
    }

    #[tokio::test]
    async fn test_calculation_workflow() {
        let done = Memory::default();
        let workflow = only(&calculator(&done));
        let asked = workflow.run("multiply 15.5 2.0".to_owned()).await.unwrap();
        let (id, question) = find::<Calculation>(&asked.requests());
        assert_eq!(question.operation, "multiply");
        assert_eq!(question.operands, [15.5, 2.0]);
        is_idle(&workflow.resume().answer(id, 31.0).await.unwrap());
        assert_eq!(done.get(), [(question, 31.0)]);
    }

    #[tokio::test]
    async fn test_invalid_calculation_input() {
        let done = Memory::default();
        let run = only(&calculator(&done)).run("invalid input".to_owned());
        is_idle(&run.await.unwrap());
        assert_eq!(done.get(), []);
    }

    #[tokio::test]
    async fn test_multiple_requests_workflow() {
        let answers = Memory::default();
        let workflow = only(&multi_executor(&answers));
        let asked = workflow.run("start batch".to_owned()).await.unwrap();
        let requests = asked.requests();
        assert_eq!(requests.len(), 2);
        let (approval, _) = find::<UserApproval>(&requests);
        let (calculation, _) = find::<Calculation>(&requests);
        let run = workflow.resume().answer(approval, true);
        is_idle(&run.answer(calculation, 50.0).await.unwrap());
        assert_eq!(answers.get(), ["approval true", "calculation 50"]);
    }

    #[tokio::test]
    async fn test_workflow_state_with_pending_requests() {
        let workflow = only(&approval_executor(&Memory::default()));
        let (events, _) = read(workflow.run("test operation".to_owned()).stream()).await;
        let last = states(&events).last().copied();
        assert_eq!(last, Some(RunState::IdleWithPendingRequests));
        assert_eq!(workflow.status(), RunState::IdleWithPendingRequests);
        let mut requests = events.iter().filter_map(|event| match event {
            agent_framework_workflows::WorkflowEvent::Request(request) => Some(request),
            _ => None,
        });
        let id = &requests.next().unwrap().request_id;
        is_idle(&workflow.resume().answer(id, true).await.unwrap());
    }
}
