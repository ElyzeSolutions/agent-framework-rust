//! Workflows for the tests, and somebody who calls their host.

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Content, Error, ErrorKind, Result};
use agent_framework_foundry_hosting::{HostConfig, UriPolicy, WorkflowSource, WorkflowTurn};
use agent_framework_foundry_hosting_responses::{
    ResponseStore, ResponsesRequest, ResponsesWorkflowHost,
};
use agent_framework_workflows::{
    Context, DataType, DataValue, Executor, Workflow, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::crash::Life;
use super::states::States;
use super::{Caller, Reply, answers, local, map};

/// What an executor saw. A clone is the same list.
#[derive(Clone, Default)]
pub(crate) struct Notes(Arc<Mutex<Vec<String>>>);

impl Notes {
    pub(crate) fn add(&self, note: impl Into<String>) {
        self.0.lock().unwrap().push(note.into());
    }

    pub(crate) fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    pub(crate) fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Ticket {
    text: String,
    #[serde(default = "one")]
    increment: i64,
}

fn one() -> i64 {
    1
}

impl WorkflowData for Ticket {
    fn data_type() -> DataType {
        DataType::named("ticket")
    }
}

pub(crate) fn flow(start: &Executor) -> Workflow {
    let build = WorkflowBuilder::new(start).name("native-responses");
    build.build().unwrap()
}

/// Adds the number of a ticket to a sum in the shared state.
pub(crate) fn counter(notes: &Notes) -> Executor {
    let notes = notes.clone();
    let count = move |ticket: Ticket, ctx: Context<(), Value>| {
        notes.add(&*ticket.text);
        async move {
            let count = ctx.get_state::<i64>("count")?.unwrap_or(0) + ticket.increment;
            ctx.set_state("count", count)?;
            ctx.output(json!({"text": ticket.text, "count": count}));
            Ok(())
        }
    };
    Executor::function("counter", count).unwrap()
}

/// Asks the same question two times, and says each decision.
pub(crate) fn review(decisions: &Notes) -> Executor {
    let ask = |message: String, ctx: Context| async move {
        ctx.ask_with_id::<_, bool>("first", message.clone());
        ctx.ask_with_id::<_, bool>("second", message);
        Ok(())
    };
    let decisions = decisions.clone();
    let decide = move |question: String, yes: bool, ctx: Context<(), String>| {
        decisions.add(yes.to_string());
        async move {
            ctx.output(format!("{question}:{yes}"));
            Ok(())
        }
    };
    let build = Executor::builder("review").on(ask).on_answer(decide);
    build.build().unwrap()
}

/// Asks for the approval of two calls, `first` and `second`.
pub(crate) fn approvals() -> Executor {
    let ask = |path: String, ctx: Context| async move {
        for id in ["first", "second"] {
            let arguments = json!({"path": path}).to_string();
            let mut call = Content::function_call(format!("call-{id}"), "delete", arguments);
            call.as_function_call_mut().unwrap().id = Some(id.to_owned());
            ctx.ask_with_id::<_, Content>(id, Content::approval_request(id, call));
        }
        Ok(())
    };
    let decide = |_: Content, answer: Content, ctx: Context<(), String>| async move {
        let answer = answer.as_approval_response().unwrap();
        ctx.output(format!("{}:{}", answer.id, answer.approved));
        Ok(())
    };
    let build = Executor::builder("approvals").on(ask).on_answer(decide);
    build.build().unwrap()
}

/// Gives these values one after the other, and then fails when `fails`.
pub(crate) fn says(values: Vec<DataValue>, fails: bool) -> Executor {
    let say = move |_: String, ctx: Context<(), DataValue>| {
        let values = values.clone();
        async move {
            for value in values {
                ctx.output(value);
            }
            if fails {
                return Err(broken("workflow failed").into());
            }
            Ok(())
        }
    };
    Executor::function("says", say).unwrap()
}

pub(crate) fn broken(text: &'static str) -> Error {
    Error::new(ErrorKind::Other, text)
}

/// A turn with the text, or with the answers to all open questions.
pub(crate) fn text_turn(request: &ResponsesRequest) -> Result<WorkflowTurn> {
    if is_answer(request) {
        return WorkflowTurn::replies(request.workflow_replies(&UriPolicy::default())?);
    }
    Ok(WorkflowTurn::input(request.input_text()))
}

/// The same with a [`Ticket`] in the text.
pub(crate) fn ticket_turn(request: &ResponsesRequest) -> Result<WorkflowTurn> {
    if is_answer(request) {
        return text_turn(request);
    }
    let ticket: Ticket = serde_json::from_str(&request.input_text())?;
    Ok(WorkflowTurn::input(ticket))
}

pub(crate) fn is_answer(request: &ResponsesRequest) -> bool {
    let mut items = request.input_items().iter();
    items.any(|item| {
        let kind = item["type"].as_str();
        matches!(
            kind,
            Some("function_call_output" | "computer_call_output" | "mcp_approval_response")
        )
    })
}

type Make = dyn Fn(Arc<ResponsesRequest>) -> BoxFuture<'static, Result<Workflow>> + Send + Sync;
type Parse = dyn Fn(&ResponsesRequest) -> Result<WorkflowTurn> + Send + Sync;
type Change = dyn Fn(ResponsesWorkflowHost) -> ResponsesWorkflowHost + Send + Sync;

/// A host for workflows. A clone has the same stores, so it is the same service after a restart.
#[derive(Clone)]
pub(crate) struct Flows {
    make: Arc<Make>,
    parse: Arc<Parse>,
    change: Arc<Change>,
    pub(crate) answers: Arc<dyn ResponseStore>,
    pub(crate) states: States,
}

impl Flows {
    /// Builds a workflow for each request, and reads a text or answers.
    pub(crate) fn new(make: impl Fn() -> Workflow + Send + Sync + 'static) -> Self {
        Self::made_by(move |_| {
            let workflow = make();
            Box::pin(std::future::ready(Ok(workflow)))
        })
    }

    pub(crate) fn made_by(
        make: impl Fn(Arc<ResponsesRequest>) -> BoxFuture<'static, Result<Workflow>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            make: Arc::new(make),
            parse: Arc::new(text_turn),
            change: Arc::new(|host| host),
            answers: answers(),
            states: States::default(),
        }
    }

    /// Counts tickets.
    pub(crate) fn counting() -> Self {
        Self::new(|| flow(&counter(&Notes::default()))).parse(ticket_turn)
    }

    pub(crate) fn parse(
        mut self,
        parse: impl Fn(&ResponsesRequest) -> Result<WorkflowTurn> + Send + Sync + 'static,
    ) -> Self {
        self.parse = Arc::new(parse);
        self
    }

    pub(crate) fn with(
        mut self,
        change: impl Fn(ResponsesWorkflowHost) -> ResponsesWorkflowHost + Send + Sync + 'static,
    ) -> Self {
        self.change = Arc::new(change);
        self
    }

    /// Another program with the same stores.
    pub(crate) fn becomes(&self, other: &Self) -> Self {
        Self {
            answers: Arc::clone(&self.answers),
            states: self.states.clone(),
            ..other.clone()
        }
    }

    pub(crate) fn host(&self) -> ResponsesWorkflowHost {
        let make = Arc::clone(&self.make);
        let parse = Arc::clone(&self.parse);
        let source = WorkflowSource::new(move |request| make(request));
        let host = ResponsesWorkflowHost::new(source, move |request: Arc<ResponsesRequest>| {
            let turn = parse(&request);
            std::future::ready(turn)
        });
        let host = host.responses(Arc::clone(&self.answers));
        (self.change)(host.state(Arc::new(self.states.clone())))
    }

    /// Somebody who calls a new server with these stores.
    pub(crate) fn caller(&self) -> FlowCaller {
        FlowCaller(known(&Caller::local(self.host())))
    }

    /// The same with the end of the server.
    pub(crate) fn life(&self) -> (FlowCaller, Life) {
        let config = HostConfig {
            session_id: "sandbox".to_owned(),
            ..local()
        };
        let life = Life::new(self.host(), config);
        (FlowCaller(known(&life.caller)), life)
    }
}

fn known(caller: &Caller) -> Caller {
    let caller = caller.as_user("user");
    caller.with_header("x-agent-foundry-call-id", "call")
}

/// Calls the host of a workflow from the sandbox `sandbox`.
#[derive(Clone)]
pub(crate) struct FlowCaller(pub(crate) Caller);

impl FlowCaller {
    pub(crate) fn as_user(&self, user: &str) -> Self {
        Self(self.0.as_user(user))
    }

    /// The body of a request with more fields.
    pub(crate) fn body(input: impl Into<Value>, more: Value) -> Value {
        let mut body = map(json!({"input": input.into(), "agent_session_id": "sandbox"}));
        body.extend(map(more));
        Value::Object(body)
    }

    pub(crate) async fn send(&self, input: impl Into<Value>, more: Value) -> Reply {
        self.0.send(Self::body(input, more)).await
    }

    pub(crate) async fn say(&self, input: impl Into<Value>) -> Reply {
        self.send(input, json!({})).await
    }

    /// The next turn after an answer.
    pub(crate) async fn follow(&self, input: impl Into<Value>, reply: &Reply) -> Reply {
        self.follow_as(input, reply, false).await
    }

    pub(crate) async fn follow_as(
        &self,
        input: impl Into<Value>,
        reply: &Reply,
        is_stream: bool,
    ) -> Reply {
        let more = json!({"previous_response_id": reply.id(), "stream": is_stream});
        self.send(input, more).await
    }

    pub(crate) async fn stored(&self, id: &str) -> Value {
        self.0.get(&format!("/responses/{id}")).await.json()
    }
}

/// A result for a question.
pub(crate) fn result(call_id: &str, output: impl Into<Value>) -> Value {
    json!({"type": "function_call_output", "call_id": call_id, "output": output.into()})
}

pub(crate) fn decision(id: &str, approve: bool) -> Value {
    json!({"type": "mcp_approval_response", "approval_request_id": id, "approve": approve})
}

/// The ids of the function calls in an answer.
pub(crate) fn calls_of(reply: &Reply) -> Vec<String> {
    let calls = reply.output_of("function_call").into_iter();
    calls
        .map(|call| call["call_id"].as_str().unwrap().to_owned())
        .collect()
}

/// The texts of all messages in an answer.
pub(crate) fn texts(answer: &Value) -> Vec<String> {
    let items = answer["output"].as_array().unwrap().iter();
    let items = items.filter(|item| item["type"] == "message");
    let parts = items.flat_map(|item| item["content"].as_array().unwrap());
    parts
        .filter_map(|part| part["text"].as_str().map(str::to_owned))
        .collect()
}
