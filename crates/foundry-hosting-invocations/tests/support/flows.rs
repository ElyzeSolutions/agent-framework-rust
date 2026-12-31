//! Workflows for the tests, and the forms of their requests.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Content, Result};
use agent_framework_foundry_hosting::{RequestContext, WorkflowSource, WorkflowTurn};
use agent_framework_foundry_hosting_invocations::{InvocationRequest, InvocationsWorkflowHost};
use agent_framework_workflows::{
    Context, DataType, DataValue, Executor, Workflow, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::states::States;

macro_rules! data {
    ($($name:ident => $text:literal,)*) => {$(
        impl WorkflowData for $name {
            fn data_type() -> DataType {
                DataType::named($text)
            }
        }
    )*};
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Ticket {
    pub(crate) ticket_id: String,
    pub(crate) question: String,
}

impl Ticket {
    pub(crate) fn new(id: &str) -> Self {
        Self {
            ticket_id: id.to_owned(),
            question: "Help".to_owned(),
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct TicketState {
    turns: u32,
    last_ticket: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct TicketReview {
    ticket_id: String,
    reviewer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct TicketDecision {
    pub(crate) approved: bool,
}

data! {
    Ticket => "ticket",
    TicketReview => "ticket-review",
    TicketDecision => "ticket-decision",
}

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
}

pub(crate) fn flow(name: &str, start: &Executor) -> Workflow {
    WorkflowBuilder::new(start).name(name).build().unwrap()
}

/// The id of the call for which an executor works.
pub(crate) fn call_of<S, Y>(ctx: &Context<S, Y>) -> String
where
    S: agent_framework_workflows::DataTypes,
    Y: agent_framework_workflows::DataTypes,
{
    let values = ctx.values().unwrap();
    let context = values.get::<RequestContext>().unwrap();
    let call = context.call_id.as_ref();
    call.map_or("none", |id| id.as_str()).to_owned()
}

/// Counts the tickets of its conversation, and notes the ticket and the call.
pub(crate) fn tickets_as(id: &str, notes: &Notes) -> Executor {
    let notes = notes.clone();
    let count = move |ticket: Ticket, ctx: Context<(), Value>| {
        let notes = notes.clone();
        async move {
            notes.add(format!("{}/{}", ticket.ticket_id, call_of(&ctx)));
            let state: TicketState = ctx.get_state("tickets")?.unwrap_or_default();
            let turns = state.turns + 1;
            let last_ticket = Some(ticket.ticket_id.clone());
            ctx.set_state("tickets", TicketState { turns, last_ticket })?;
            ctx.output(
                json!({"ticket": ticket, "turn": turns, "previous_ticket": state.last_ticket}),
            );
            Ok(())
        }
    };
    Executor::function(id.to_owned(), count).unwrap()
}

pub(crate) fn tickets(notes: &Notes) -> Workflow {
    flow("tickets", &tickets_as("ticket-start", notes))
}

/// Asks two persons about a ticket. `starts` has the tickets, and `replies` the decisions.
pub(crate) fn reviews(starts: &Notes, replies: &Notes) -> Workflow {
    let (starts, replies) = (starts.clone(), replies.clone());
    let build = Executor::builder("ticket-review").on(move |ticket: Ticket, ctx: Context| {
        starts.add(&*ticket.ticket_id);
        async move {
            for reviewer in ["support", "security"] {
                ctx.ask::<_, TicketDecision>(TicketReview {
                    ticket_id: ticket.ticket_id.clone(),
                    reviewer: reviewer.to_owned(),
                });
            }
            Ok(())
        }
    });
    let decide = move |review: TicketReview, reply: TicketDecision, ctx: Context<(), Value>| {
        replies.add(format!("{}:{}", review.reviewer, reply.approved));
        async move {
            ctx.output(json!({"reviewer": review.reviewer, "approved": reply.approved}));
            Ok(())
        }
    };
    flow("reviews", &build.on_answer(decide).build().unwrap())
}

/// Asks two persons for the approval of a call.
pub(crate) fn approvals(decisions: &Notes) -> Workflow {
    let build = Executor::builder("approval").on(|ticket: Ticket, ctx: Context| async move {
        for reviewer in ["support", "security"] {
            let arguments = json!({"ticket_id": ticket.ticket_id, "reviewer": reviewer});
            let call = Content::function_call(reviewer, "approve_ticket", arguments.to_string());
            let question = Content::approval_request(format!("approval-{reviewer}"), call);
            ctx.ask::<Content, Content>(question);
        }
        Ok(())
    });
    let decisions = decisions.clone();
    let decide = move |_: Content, reply: Content, ctx: Context<(), Value>| {
        let approved = reply.as_approval_response().unwrap().approved;
        decisions.add(approved.to_string());
        async move {
            ctx.output(json!({"approved": approved}));
            Ok(())
        }
    };
    flow("approvals", &build.on_answer(decide).build().unwrap())
}

/// Gives these values for each text. When `pause` is there, it asks a question before this value.
pub(crate) fn scripted(values: Vec<DataValue>, pause: Option<usize>) -> Workflow {
    let build = Executor::builder("scripted").on(move |_: String, ctx: Context<(), DataValue>| {
        let values = values.clone();
        async move {
            let count = values.len();
            for (index, value) in values.into_iter().enumerate() {
                if pause == Some(index) {
                    ctx.ask_with_id::<_, bool>("confirm", "Go on?".to_owned());
                }
                ctx.output(value);
            }
            if pause == Some(count) {
                ctx.ask_with_id::<_, bool>("confirm", "Go on?".to_owned());
            }
            Ok(())
        }
    });
    let decide = |_: String, reply: bool, ctx: Context<(), DataValue>| async move {
        ctx.output(DataValue::new(format!("confirmed:{reply}")));
        Ok(())
    };
    flow("scripted", &build.on_answer(decide).build().unwrap())
}

/// `{"ticket_id": ..}`, or `{"responses": {id: {"approved": ..}}}`, each with `stream`.
pub(crate) fn ticket_turn(body: &Value) -> Result<WorkflowTurn> {
    let turn = match body["responses"].as_object() {
        Some(replies) => WorkflowTurn::replies(replies.iter().map(|(id, reply)| {
            let approved = reply["approved"].as_bool().unwrap();
            (id, DataValue::new(TicketDecision { approved }))
        }))?,
        None => WorkflowTurn::input(Ticket::new(body["ticket_id"].as_str().unwrap_or("T"))),
    };
    Ok(turn.with_stream(body["stream"] == true))
}

/// `{"text": ..}`, or `{"responses": {id: ..}}`, each with `stream`.
pub(crate) fn text_turn(body: &Value) -> Result<WorkflowTurn> {
    let turn = match body["responses"].as_object() {
        Some(replies) => {
            let reply =
                |(id, reply): (&String, &Value)| (id.clone(), DataValue::json(reply.clone()));
            WorkflowTurn::replies(replies.iter().map(reply))?
        }
        None => WorkflowTurn::input(body["text"].as_str().unwrap_or("hello").to_owned()),
    };
    Ok(turn.with_stream(body["stream"] == true))
}

/// A host whose program builds a workflow for each request.
pub(crate) fn host(
    states: &States,
    make: impl Fn() -> Workflow + Send + Sync + 'static,
    read: fn(&Value) -> Result<WorkflowTurn>,
) -> InvocationsWorkflowHost {
    let source = WorkflowSource::new(move |_: Arc<InvocationRequest>| {
        let workflow = make();
        async move { Ok(workflow) }
    });
    let parse = move |request: Arc<InvocationRequest>| async move { read(&request.json()?) };
    InvocationsWorkflowHost::new(source, parse).state(Arc::new(states.clone()))
}

/// Answers all questions in the same way.
pub(crate) fn decide_all(questions: &[Value], approved: bool, is_stream: bool) -> Value {
    let reply = |question: &Value| {
        let id = question["request_id"].as_str().unwrap().to_owned();
        (id, json!({"approved": approved}))
    };
    let replies: serde_json::Map<String, Value> = questions.iter().map(reply).collect();
    json!({"responses": replies, "stream": is_stream})
}
