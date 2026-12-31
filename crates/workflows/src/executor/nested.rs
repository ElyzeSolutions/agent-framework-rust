//! A workflow as one executor of another workflow.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::warn;

use super::handler::{AnswerHandler, Handler, Types};
use super::{Context, Executor, HandlerResult};
use crate::{
    Any, BoxError, DataType, DataValue, RequestInfo, Workflow, WorkflowData, WorkflowResult,
    WorkflowRun,
};

const CHECKPOINT: &str = "sub_workflow_checkpoint";

/// Makes one executor out of a workflow.
///
/// The executor takes what the inner workflow takes, and sends each output of the inner workflow to the next executors. A request of
/// the inner workflow goes to the next executors as a [`SubWorkflowRequest`], so one of them can answer it. The state of the inner
/// workflow is a part of the checkpoints of the outer one.
///
/// ```
/// # use agent_framework_workflows::{Context, Executor, SubWorkflow, WorkflowBuilder};
/// # async fn example() -> Result<(), agent_framework_core::types::Error> {
/// # let upper = Executor::function("upper", |text: String, ctx: Context<(), String>| async move {
/// #     ctx.output(text.to_uppercase());
/// #     Ok(())
/// # })?;
/// let inner = WorkflowBuilder::new(&upper).build()?;
/// let step = SubWorkflow::new("shout", &inner).direct_output().build()?;
/// let outer = WorkflowBuilder::new(&step).build()?;
/// let result = outer.run("hello".to_owned()).await?;
/// assert_eq!(result.outputs::<String>(), ["HELLO"]);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
#[must_use]
pub struct SubWorkflow {
    id: Arc<str>,
    workflow: Workflow,
    direct_output: bool,
    propagate_requests: bool,
}

impl SubWorkflow {
    /// Starts an executor with this id around the workflow.
    pub fn new(id: impl Into<Arc<str>>, workflow: &Workflow) -> Self {
        Self {
            id: id.into(),
            workflow: workflow.clone(),
            direct_output: false,
            propagate_requests: false,
        }
    }

    /// The outputs of the inner workflow become outputs of the outer one, and no messages.
    pub const fn direct_output(mut self) -> Self {
        self.direct_output = true;
        self
    }

    /// The requests of the inner workflow go directly to the outside, with the same id.
    pub const fn propagate_requests(mut self) -> Self {
        self.propagate_requests = true;
        self
    }

    /// The workflow inside.
    #[must_use]
    pub const fn workflow(&self) -> &Workflow {
        &self.workflow
    }

    /// True after [`SubWorkflow::direct_output`].
    #[must_use]
    pub const fn has_direct_output(&self) -> bool {
        self.direct_output
    }

    /// True after [`SubWorkflow::propagate_requests`].
    #[must_use]
    pub const fn propagates_requests(&self) -> bool {
        self.propagate_requests
    }

    /// Makes the executor.
    ///
    /// # Errors
    ///
    /// The id is empty.
    pub fn build(self) -> Result<Executor> {
        if self.workflow.0.settings.storage.is_some() {
            warn!(
                "Sub workflow {} has its own checkpoint storage. The outer workflow already keeps the state of its sub workflows in \
                 its checkpoints, so a storage of their own is needed only for checkpoints between the rounds of the outer workflow.",
                self.id
            );
        }
        let workflow = self.workflow.clone();
        let mut build = Executor::builder(Arc::clone(&self.id)).kind("WorkflowExecutor");
        build.nest(self.clone());
        let types = self.types();
        let this = Arc::new(self);
        for input in workflow.input_types() {
            let (this, workflow) = (Arc::clone(&this), workflow.clone());
            build.add(Handler::untyped(
                input,
                &types,
                move |data| {
                    let start = workflow.graph().executor(workflow.start_id());
                    start.is_some_and(|start| start.can_take(data))
                },
                move |data, ctx| {
                    let this = Arc::clone(&this);
                    async move { this.take(data, &ctx).await }
                },
            ));
        }
        let own = Arc::clone(&this);
        build.add(Handler::untyped(
            SubWorkflowResponse::data_type(),
            &types,
            DataValue::is::<SubWorkflowResponse>,
            move |data, ctx| {
                let this = Arc::clone(&own);
                async move {
                    let response = data.get::<SubWorkflowResponse>();
                    let response = response.ok_or("The response has no readable content.")?;
                    let request = &response.request;
                    let (id, question) = (&request.request_id, &request.data);
                    this.answer(id, question, response.data, &ctx).await
                }
            },
        ));
        if this.propagate_requests {
            let (own, workflow) = (Arc::clone(&this), workflow.clone());
            build.add_answer(AnswerHandler::untyped(
                &types,
                move |question, answer| can_answer(&workflow, question, answer),
                move |question, answer, ctx| {
                    let this = Arc::clone(&own);
                    async move {
                        let id = ctx.request_id().ok_or("The answer has no request id.")?;
                        this.answer(id, &question, answer, &ctx).await
                    }
                },
            ));
        }
        let (restored, checked) = (workflow.clone(), workflow.clone());
        build
            .on_cancel(move |request, ctx| {
                let this = Arc::clone(&this);
                async move { this.cancel(&request.request_id, &ctx).await }
            })
            .check_answers(move |request, answer| checked.check_answer(request, answer))
            .on_save(move || {
                let workflow = workflow.clone();
                async move {
                    let saved = serde_json::to_value(workflow.capture().await?)?;
                    Ok(JsonMap::from_iter([(CHECKPOINT.to_owned(), saved)]))
                }
            })
            .on_restore(move |values| {
                let workflow = restored.clone();
                async move { restore(&workflow, values).await }
            })
            .build()
    }

    fn types(&self) -> Types {
        let mut types = Types::default();
        let outputs = self.workflow.output_types();
        if self.direct_output {
            types.yields = outputs;
        } else {
            types.sends = outputs;
        }
        let mut executors = self.workflow.graph().executors().iter();
        if !self.propagate_requests && executors.any(Executor::has_answers) {
            types.sends.push(SubWorkflowRequest::data_type());
        }
        types
    }

    async fn take(&self, input: DataValue, ctx: &Context<Any, Any>) -> HandlerResult {
        let open = self.workflow.open_requests().len();
        if open > 0 {
            // Safe in a log: `open` is a number.
            warn!(
                "WorkflowExecutor {} received a new input message while its sub-workflow ({}) still has {open} pending request(s) \
                 from an unfinished request/response cycle. The inputs share the state of the sub-workflow.",
                self.id,
                self.workflow.id()
            );
        }
        let run = self.equip(self.workflow.run(input), ctx)?;
        self.pass_on(&run.await?, ctx);
        Ok(())
    }

    async fn answer(
        &self,
        id: &str,
        question: &DataValue,
        answer: DataValue,
        ctx: &Context<Any, Any>,
    ) -> HandlerResult {
        let open = self.workflow.open_requests();
        // A late answer must not reach a newer question with the same id.
        let is_asked = |one: &RequestInfo| one.request_id == id && is_same(&one.data, question);
        if !open.iter().any(is_asked) {
            warn!(
                "WorkflowExecutor {} received a response for an unknown or already-handled request_id: {id}. This response will be \
                 ignored.",
                self.id
            );
            return Ok(());
        }
        let run = self.workflow.resume().answer(id, answer);
        let result = self.equip(run, ctx)?.await?;
        self.pass_on(&result, ctx);
        Ok(())
    }

    async fn cancel(&self, id: &str, ctx: &Context<Any, Any>) -> HandlerResult {
        let run = self.workflow.resume().cancel([id]);
        let result = self.equip(run, ctx)?.await?;
        self.pass_on(&result, ctx);
        Ok(())
    }

    /// Gives the inner run the tools and the values of the outer one.
    fn equip(&self, run: WorkflowRun, ctx: &Context<Any, Any>) -> Result<WorkflowRun> {
        let run = run.tools(ctx.tools().iter().cloned());
        let run = run.typed_values(ctx.typed_values());
        let run = run.choose_options(ctx.choose_options());
        Ok(match ctx.run_values()? {
            Some(values) => run.values(values.inside(&self.id, self.workflow.graph())),
            None => run,
        })
    }

    /// Shows the result of the inner run to the outer workflow.
    fn pass_on(&self, result: &WorkflowResult, ctx: &Context<Any, Any>) {
        for output in result.output_values() {
            if self.direct_output {
                ctx.output(output.clone());
            } else {
                ctx.send(output.clone());
            }
        }
        for output in result.intermediate_values() {
            ctx.show_progress(output.clone());
        }
        if result.is_halted() {
            ctx.halt();
        }
        for request in result.requests() {
            if self.propagate_requests {
                let (question, answer) = (request.data.clone(), request.response_type.clone());
                ctx.ask_value(&request.request_id, question, answer);
            } else {
                ctx.send(SubWorkflowRequest {
                    request: request.clone(),
                    executor_id: self.id.to_string(),
                });
            }
        }
    }
}

/// A value without a JSON form cannot be compared. It is never in a checkpoint, so it comes from this process.
fn is_same(one: &DataValue, other: &DataValue) -> bool {
    match (one.to_json(), other.to_json()) {
        (Ok(one), Ok(other)) => one == other,
        _ => true,
    }
}

/// True when the inner workflow can use the answer. An answer that nobody reads is good, too.
fn can_answer(workflow: &Workflow, question: &DataValue, answer: &DataValue) -> bool {
    let executors = workflow.graph().executors();
    let reads = |one: &Executor| one.takes_answer(question, answer);
    let wants = |one: &Executor| one.can_answer(question.data_type(), answer.data_type());
    executors.iter().any(reads) || !executors.iter().any(wants)
}

async fn restore(workflow: &Workflow, mut values: JsonMap) -> Result<(), BoxError> {
    if let Some(saved) = values
        .remove(CHECKPOINT)
        .filter(|saved| *saved != Value::Null)
    {
        workflow.take_back(serde_json::from_value(saved)?).await?;
    }
    Ok(())
}

/// A request of an inner workflow on its way through the outer one, see [`SubWorkflow`].
///
/// An executor of the outer workflow can answer it with [`SubWorkflowRequest::answer`], or ask the outside with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SubWorkflowRequest {
    /// The request.
    pub request: RequestInfo,
    /// The executor of the outer workflow that has the inner workflow inside. The answer goes to it.
    pub executor_id: String,
}

impl SubWorkflowRequest {
    /// The question as this type, if it is one.
    #[must_use]
    pub fn question<T: WorkflowData>(&self) -> Option<T> {
        self.request.data.get()
    }

    /// Makes the message with the answer. Send it to the executor [`SubWorkflowRequest::executor_id`].
    ///
    /// # Errors
    ///
    /// The answer has another type than the inner workflow wants.
    pub fn answer(&self, answer: impl WorkflowData) -> Result<SubWorkflowResponse> {
        let data = answer.into_value();
        let (found, wanted) = (data.data_type(), &self.request.response_type);
        if !found.can_fit(wanted) {
            let id = &self.request.request_id;
            let text = format!(
                "Response data type {found} does not match expected type {wanted} for request_id {id}"
            );
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(SubWorkflowResponse {
            data,
            request: self.request.clone(),
        })
    }
}

impl WorkflowData for SubWorkflowRequest {
    fn data_type() -> DataType {
        DataType::named("sub_workflow_request")
    }
}

/// The answer to a [`SubWorkflowRequest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SubWorkflowResponse {
    /// The answer.
    pub data: DataValue,
    /// The request that it answers.
    pub request: RequestInfo,
}

impl WorkflowData for SubWorkflowResponse {
    fn data_type() -> DataType {
        DataType::named("sub_workflow_response")
    }
}
