//! Python: `core/tests/workflow/test_workflow.py`.

mod checkpoints;
mod one_run;
mod outputs;
mod runs;
mod state;
mod streams;

use agent_framework_workflows::{
    Any, Context, DataType, Executor, Workflow, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Number {
    pub data: i64,
}

impl WorkflowData for Number {
    fn data_type() -> DataType {
        DataType::named("number_message")
    }
}

pub const fn number(data: i64) -> Number {
    Number { data }
}

/// Counts up to `limit`, then yields the number.
pub fn increment(id: &str, limit: i64, increment: i64) -> Executor {
    let handler = move |message: Number, ctx: Context<Number, i64>| async move {
        if message.data < limit {
            ctx.send(number(message.data + increment));
        } else {
            ctx.output(message.data);
        }
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

/// Yields the sum of a fan-in.
pub fn aggregator(id: &str) -> Executor {
    let handler = |messages: Vec<Number>, ctx: Context<Any, i64>| async move {
        ctx.output(messages.iter().map(|one| one.data).sum::<i64>());
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

/// Two executors that count together to 10.
pub fn counting_loop() -> WorkflowBuilder {
    let (a, b) = (
        increment("executor_a", 10, 1),
        increment("executor_b", 10, 1),
    );
    WorkflowBuilder::new(&a).edge(&a, &b).edge(&b, &a)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Question {
    pub prompt: String,
}

impl WorkflowData for Question {
    fn data_type() -> DataType {
        DataType::named("mock_request")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Approval {
    pub approved: bool,
}

impl WorkflowData for Approval {
    fn data_type() -> DataType {
        DataType::named("approval_message")
    }
}

pub const YES: Approval = Approval { approved: true };

/// Asks before it yields the number.
pub fn approver(id: &str) -> Executor {
    let build = Executor::builder(id).on(|message: Number, ctx: Context| async move {
        ctx.set_state(ctx.executor_id(), message.data)?;
        ctx.ask::<_, Approval>(Question {
            prompt: "Mock approval request".into(),
        });
        Ok(())
    });
    let build = build.on_answer(
        |_: Question, answer: Approval, ctx: Context<Number, i64>| async move {
            let data = ctx.get_state(ctx.executor_id())?.unwrap();
            if answer.approved {
                ctx.output(data);
            } else {
                ctx.send(number(data));
            }
            Ok(())
        },
    );
    build.build().unwrap()
}

/// Takes texts and does nothing.
pub fn simple() -> Executor {
    super::helpers::silent_executor("test_executor")
}

/// The simple executor with an edge to itself.
pub fn simple_loop() -> WorkflowBuilder {
    let one = simple();
    WorkflowBuilder::new(&one).edge(&one, &one)
}

pub fn only(executor: &Executor) -> Workflow {
    WorkflowBuilder::new(executor).build().unwrap()
}
