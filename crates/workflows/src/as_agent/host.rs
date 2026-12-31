//! What differs between a graph and a function when it is an agent.

use agent_framework_core::types::{
    Arguments, Content, ContentKind, Error, ErrorKind, FunctionCall, JsonMap, Message, Result,
};
use agent_framework_core::{Agent, StateId, Tool, Values};
use serde_json::Value;
use tracing::debug;
use uuid::Uuid;

use super::{WorkflowAgent, answers, request};
use crate::run::{Hold, Runs};
use crate::{
    Conversation, DataType, DataValue, Executor, FunctionWorkflow, RequestInfo, RunState,
    RunValues, State, Workflow, WorkflowData as _, WorkflowRun,
};

/// The answers of the caller, each with the id of its request.
pub type Answers = Vec<(String, DataValue)>;

/// What a run gives to the agents of the workflow.
pub struct Given {
    pub(super) run_values: Option<RunValues>,
    pub(super) values: Values,
    pub(super) tools: Vec<Tool>,
}

/// A workflow that can be an agent. Only this crate has them.
pub trait Hosted: Runs {
    /// The id of an agent with this name, when the program gives none.
    fn agent_id(name: &str) -> String;

    /// Refuses a workflow that cannot take messages.
    fn check(&self) -> Result<()>;

    /// True when the workflow has its own storage for checkpoints.
    fn has_storage(&self) -> bool;

    /// The answers in these messages. `None` when the messages are the input of a new run.
    fn answers(&self, input: &[Message]) -> Result<Option<Answers>>;

    /// Goes on with an answer or from a checkpoint.
    fn go_on(&self) -> WorkflowRun<Self>;

    /// Starts a new run. The context is the history and the messages of context providers.
    fn begin(&self, context: Vec<Message>, input: Vec<Message>) -> Result<WorkflowRun<Self>>;

    /// Keeps every other run away while an agent works. A function has nothing that an agent looks at between runs.
    fn hold(&self) -> Result<Option<Hold>> {
        Ok(None)
    }

    /// Who remembers the conversation.
    fn conversation(&self) -> Conversation {
        Conversation::EachRun
    }

    /// The memories that a run uses. There is always one: the workflow has its state and the open requests.
    fn state_ids(&self) -> Vec<StateId>;

    /// The agents inside. Nobody can see into a function.
    fn agents(&self) -> Vec<&Arc<dyn Agent>> {
        Vec::new()
    }

    /// The state that all executors share and that a checkpoint has.
    fn shared_state(&self) -> Option<&State> {
        None
    }

    /// Lets the executors of the workflow forget the conversation.
    fn forget(&self) {}

    /// Adds what the agents of the workflow get.
    fn give(run: WorkflowRun<Self>, given: Given) -> WorkflowRun<Self>;

    /// The content that asks the caller.
    fn ask(request: &RequestInfo) -> Content;
}

impl Hosted for Workflow {
    fn agent_id(_: &str) -> String {
        let id = Uuid::new_v4().simple().to_string();
        format!("WorkflowAgent_{}", id.get(..8).unwrap_or_default())
    }

    fn check(&self) -> Result<()> {
        let messages = DataType::list(Message::data_type());
        if self.input_types().iter().any(|one| messages.fits(one)) {
            return Ok(());
        }
        Err(Error::new(
            ErrorKind::InvalidValue,
            "Workflow's start executor cannot handle list[Message]: it needs a handler for `Vec<Message>`.",
        ))
    }

    fn has_storage(&self) -> bool {
        self.0.settings.storage.is_some()
    }

    fn answers(&self, input: &[Message]) -> Result<Option<Answers>> {
        match self.status() {
            RunState::IdleWithPendingRequests => {
                answers::read(input, &self.open_requests()).map(Some)
            }
            RunState::Idle => Ok(None),
            state => {
                let text = format!(
                    "The underlying workflow is in an invalid state to restart: {state:?}. Go on from a checkpoint, or build the \
                     workflow again."
                );
                Err(Error::new(ErrorKind::Agent, text))
            }
        }
    }

    fn go_on(&self) -> WorkflowRun<Self> {
        self.resume()
    }

    fn begin(&self, mut context: Vec<Message>, input: Vec<Message>) -> Result<WorkflowRun<Self>> {
        context.extend(input);
        Ok(self.run(context))
    }

    fn hold(&self) -> Result<Option<Hold>> {
        Hold::take(self).map(Some)
    }

    fn conversation(&self) -> Conversation {
        self.0.settings.conversation
    }

    fn state_ids(&self) -> Vec<StateId> {
        Self::state_ids(self)
    }

    fn agents(&self) -> Vec<&Arc<dyn Agent>> {
        Self::agents(self)
    }

    fn shared_state(&self) -> Option<&State> {
        Some(&self.0.board.state)
    }

    fn forget(&self) {
        let executors = self.graph().executors();
        executors.iter().for_each(Executor::forget);
    }

    fn give(run: WorkflowRun<Self>, given: Given) -> WorkflowRun<Self> {
        let run = run.tools(given.tools).typed_values(given.values);
        match given.run_values {
            Some(values) => run.values(values),
            None => run,
        }
    }

    fn ask(request: &RequestInfo) -> Content {
        request::ask(request)
    }
}

impl Hosted for FunctionWorkflow {
    fn agent_id(name: &str) -> String {
        format!("FunctionalWorkflowAgent_{name}")
    }

    /// The text of a caller can be JSON for any type, so only a run can tell.
    fn check(&self) -> Result<()> {
        Ok(())
    }

    fn has_storage(&self) -> bool {
        Self::has_storage(self)
    }

    fn state_ids(&self) -> Vec<StateId> {
        vec![self.state_id()]
    }

    /// The function starts again from the beginning when the input has no answer, also while a request is open.
    fn answers(&self, input: &[Message]) -> Result<Option<Answers>> {
        let open = self.open_requests();
        let mut contents = input.iter().flat_map(|message| &message.contents);
        let is_answer = contents.any(|content| {
            matches!(
                content.kind,
                ContentKind::ApprovalResponse(_)
                    | ContentKind::FunctionResult(_)
                    | ContentKind::ComputerResult(_)
            )
        });
        if !is_answer || (open.is_empty() && takes_messages(self.input_type())) {
            return Ok(None);
        }
        let mut answers = answers::read(input, &open)?;
        for (id, answer) in &mut answers {
            let request = open.iter().find(|one| one.request_id == *id);
            let is_yes_or_no = request.is_some_and(|one| one.response_type == bool::data_type());
            if is_yes_or_no
                && let Some(content) = answer.exact::<Content>()
                && let ContentKind::ApprovalResponse(response) = &content.kind
            {
                *answer = DataValue::new(response.approved);
            }
        }
        Ok(Some(answers))
    }

    fn go_on(&self) -> WorkflowRun<Self> {
        self.resume()
    }

    fn begin(&self, mut context: Vec<Message>, input: Vec<Message>) -> Result<WorkflowRun<Self>> {
        let wanted = self.input_type();
        if takes_messages(wanted) {
            context.extend(input);
            return Ok(self.run(context));
        }
        if let [message] = input.as_slice()
            && wanted.clone().members().contains(&Message::data_type())
        {
            return Ok(self.run(message.clone()));
        }
        let texts: Vec<String> = input.iter().map(Message::text).collect();
        let text = texts.join("\n");
        if String::data_type().fits(wanted) {
            return Ok(self.run(text));
        }
        // The caller can write only text, so it is the JSON of the value.
        let value = serde_json::from_str::<Value>(&text).map_err(|error| {
            let text = format!(
                "Workflow '{}' takes {wanted}. The text of the messages is not JSON.",
                self.name()
            );
            Error::new(ErrorKind::AgentInvalidRequest, text).with_source(error)
        })?;
        Ok(self.run(value))
    }

    fn give(run: WorkflowRun<Self>, given: Given) -> WorkflowRun<Self> {
        if given.run_values.is_some() || !given.tools.is_empty() {
            debug!(
                workflow = run.workflow.name(),
                "A function has no place for the tools and the values of a run. They are not used."
            );
        }
        run.typed_values(given.values)
    }

    /// An approval, also for a question that has its own content.
    fn ask(request: &RequestInfo) -> Content {
        let id = &request.request_id;
        // A value without a JSON form cannot be shown. The request still has its id, so the caller can answer it.
        let data = request.data.to_json().unwrap_or(Value::Null);
        let arguments = JsonMap::from_iter([
            ("request_id".to_owned(), Value::from(id.as_str())),
            ("data".to_owned(), data),
        ]);
        let name = WorkflowAgent::REQUEST_FUNCTION;
        let call = FunctionCall::new(id.as_str(), name, Arguments::Map(arguments));
        let mut content = Content::approval_request(id.as_str(), call);
        let properties = &mut content.additional_properties;
        properties.insert("request_id".to_owned(), id.as_str().into());
        content
    }
}

fn takes_messages(wanted: &DataType) -> bool {
    let messages = DataType::list(Message::data_type());
    wanted.clone().members().contains(&messages)
}
