//! The answers of the model inside of one stream of an agent.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContinuationToken, OperationState,
};

/// One answer of the model. A run of an agent with tools has several.
#[derive(Default)]
struct Operation {
    response_id: Option<String>,
    open: bool,
    /// It gave a token to continue it in another request.
    continues: bool,
    /// The reader has seen its end.
    end_is_shown: bool,
}

/// All answers of the model in a stream, in their order.
///
/// A reader that keeps a token of an operation must learn when the operation is over. The last update can be held back, for example
/// next to a question to the outside. Then [`Operations::hidden_end`] gives an update that only says it.
#[derive(Default)]
pub(super) struct Operations(Vec<Operation>);

/// The place of an operation in [`Operations`].
#[derive(Clone, Copy)]
pub(super) struct Place(usize);

const fn is_end(state: Option<OperationState>) -> bool {
    matches!(state, Some(OperationState::Terminal))
}

const fn continues(token: Option<&ContinuationToken>, state: Option<OperationState>) -> bool {
    token.is_some() && !is_end(state)
}

impl Operations {
    /// Finds the operation of an update.
    pub(super) fn add(&mut self, update: &AgentResponseUpdate) -> Place {
        let id = &update.response_id;
        // An empty update after the end adds facts to the answer that has just ended. It does not begin a new one.
        let only_adds = id.is_none()
            && update.contents.is_empty()
            && update.operation_state.is_none()
            && update.continuation_token.is_none();
        let is_new = self.0.last().is_none_or(|last| {
            let differs = id.is_some() && last.response_id.is_some() && last.response_id != *id;
            differs || !(last.open || only_adds)
        });
        if is_new {
            self.0.push(Operation::default());
        }
        let place = Place(self.0.len().saturating_sub(1));
        if let Some(last) = self.0.last_mut() {
            if last.response_id.is_none() {
                last.response_id.clone_from(id);
            }
            let (token, state) = (update.continuation_token.as_ref(), update.operation_state);
            last.continues |= continues(token, state);
            last.open = (is_new || last.open) && !is_end(state);
        }
        place
    }

    /// The reader gets this update.
    pub(super) fn show(&mut self, place: Place, update: &AgentResponseUpdate) {
        if is_end(update.operation_state)
            && let Some(operation) = self.0.get_mut(place.0)
        {
            operation.end_is_shown = true;
        }
    }

    fn of_response(&self, id: Option<&str>) -> Option<&Operation> {
        let fits = |one: &Operation| {
            let own = one.response_id.as_deref();
            id.is_none() || own.is_none() || own == id
        };
        let last = self.0.last()?;
        if last.open && fits(last) {
            return Some(last);
        }
        let mut ended = self.0.iter().rev().filter(|one| !one.open);
        ended.next().filter(|one| fits(one))
    }

    /// The end of an operation that the reader could continue and whose end it has not seen.
    pub(super) fn hidden_end(&self, response: &AgentResponse) -> Option<AgentResponseUpdate> {
        if !is_end(response.operation_state) {
            return None;
        }
        let operation = self.of_response(response.response_id.as_deref())?;
        if !operation.continues || operation.end_is_shown {
            return None;
        }
        let known = operation.response_id.as_ref();
        Some(AgentResponseUpdate {
            response_id: known.or(response.response_id.as_ref()).cloned(),
            operation_state: Some(OperationState::Terminal),
            ..AgentResponseUpdate::new(Vec::<Content>::new())
        })
    }
}
