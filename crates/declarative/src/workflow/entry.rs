//! The first node: it makes the state of a workflow from its input.

use agent_framework_core::types::{Message, Result, Role};
use agent_framework_workflows::{Context, DataValue, Executor, HandlerResult, WorkflowData};

use super::node::{Call, Place, STATE, Shared};
use super::step::Step;
use crate::message;
use crate::state::WorkflowState;
use crate::value::{Record, Value};

/// The id of the first node. No action can have it.
pub(super) const ENTRY: &str = "_workflow_entry";

/// The first node of a workflow.
///
/// # Errors
///
/// None in practice: the id is good.
pub(super) fn entry(shared: &Shared) -> Result<Executor> {
    let shared = shared.clone();
    let run = move |input: DataValue, ctx: Context<Step>| {
        let shared = shared.clone();
        async move {
            // A jump back to the start brings a step and no new input.
            if input.data_type() != &Step::data_type() {
                let place: Place = ctx.cast();
                begin(&shared, place, &input)?;
            }
            ctx.send(Step::Done);
            HandlerResult::Ok(())
        }
    };
    // The next input goes on with the variables and the conversation of the last one.
    let build = Executor::builder(ENTRY).kind("Entry").remembers_caller();
    build.on(run).build()
}

fn begin(shared: &Shared, ctx: Place, input: &DataValue) -> Result<()> {
    let is = |kind: agent_framework_workflows::DataType| *input.data_type() == kind;
    let is_started = ctx.has_state(STATE);
    let mut call = Call::open(shared, ctx, Step::Done)?;
    let state = &mut call.state;
    if is(Vec::<Message>::data_type()) {
        let messages = input.get::<Vec<Message>>().unwrap_or_default();
        if !is_started {
            *state = fresh(shared, Record::new())?;
        }
        take_messages(state, messages)?;
    } else if is(Message::data_type()) {
        *state = fresh(shared, Record::new())?;
        take_messages(state, input.get::<Message>().into_iter().collect())?;
    } else {
        match Value::from(&input.to_json()?) {
            Value::Record(inputs) => *state = fresh(shared, inputs)?,
            other => {
                let text = other.to_text();
                *state = fresh(shared, Record::new().with("input", &*text))?;
                state.set_last_message(&text, "")?;
            }
        }
    }
    call.close(None)
}

fn fresh(shared: &Shared, inputs: Record) -> Result<WorkflowState> {
    let state = WorkflowState::with_limits(inputs, shared.limits)?;
    Ok(state.allowed_values(shared.values.clone()))
}

/// The last message of the user is the input of this turn. The others are the conversation before it: the action of an agent adds the
/// input itself.
fn take_messages(state: &mut WorkflowState, mut messages: Vec<Message>) -> Result<()> {
    let from_user = messages.iter().rposition(|one| one.role == Role::USER);
    let (text, id) = match from_user {
        Some(index) => about(&messages.remove(index)),
        None => messages.last().map_or_default(about),
    };
    state.set_input("input", text.as_str())?;
    let conversation = state
        .conversation_id()
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    for message in &messages {
        let value = message::to_value(message)?;
        if let Some(id) = &conversation {
            state.add_message_to(id, value.clone())?;
        }
        state.add_message(value)?;
    }
    state.set_last_message(&text, &id)
}

fn about(message: &Message) -> (String, String) {
    (
        message.text(),
        message.message_id.clone().unwrap_or_default(),
    )
}
