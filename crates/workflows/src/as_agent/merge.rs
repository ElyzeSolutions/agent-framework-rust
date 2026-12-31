//! Joins the updates of several agents.

use std::collections::HashMap;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ContentKind, Result, merge_properties,
};

use super::WorkflowAgent;
use crate::checkpoint::time;

/// The updates of one answer.
#[derive(Default)]
struct Group {
    /// The updates of each message, in the order in which the messages began.
    messages: Vec<Vec<AgentResponseUpdate>>,
    places: HashMap<String, usize>,
    /// Updates that name no message.
    loose: Vec<AgentResponseUpdate>,
}

impl Group {
    fn add(&mut self, update: AgentResponseUpdate) {
        let Some(id) = update.message_id.clone().filter(|id| !id.is_empty()) else {
            self.loose.push(update);
            return;
        };
        let next = self.messages.len();
        let place = *self.places.entry(id).or_insert(next);
        if place == next {
            self.messages.push(Vec::new());
        }
        if let Some(message) = self.messages.get_mut(place) {
            message.push(update);
        }
    }

    /// The messages, the oldest one first. A message without a time goes to the end.
    fn responses(self) -> Result<Vec<AgentResponse>> {
        let loose = (!self.loose.is_empty()).then_some(self.loose);
        let parts = self.messages.into_iter().chain(loose);
        let mut responses: Vec<AgentResponse> = parts
            .map(AgentResponse::from_updates)
            .collect::<Result<_>>()?;
        responses.sort_by_cached_key(|response| {
            let created_at = response.created_at.as_deref();
            (created_at.is_none(), created_at.and_then(time::parse))
        });
        Ok(responses)
    }
}

impl WorkflowAgent {
    /// Joins the updates of several agents that wrote at the same time.
    ///
    /// The messages of one answer stay together, in the order of their time. The result of a function without the id of an answer goes
    /// to the answer that has the call. What belongs to no answer comes last.
    ///
    /// # Errors
    ///
    /// Two parts of one function call do not join.
    pub fn merge_updates(
        updates: Vec<AgentResponseUpdate>,
        response_id: impl Into<String>,
    ) -> Result<AgentResponse> {
        let mut calls: HashMap<String, String> = HashMap::new();
        // Two agents can have calls with the same `call_id`. The framework id says which one a result answers.
        let mut own_calls: HashMap<String, String> = HashMap::new();
        for update in &updates {
            let Some(id) = update.response_id.as_ref().filter(|id| !id.is_empty()) else {
                continue;
            };
            for call in update
                .contents
                .iter()
                .filter_map(|one| one.as_function_call())
            {
                calls.insert(call.call_id.clone(), id.clone());
                own_calls.extend(call.id.clone().map(|own| (own, id.clone())));
            }
        }
        let mut groups: Vec<Group> = Vec::new();
        let mut places: HashMap<String, usize> = HashMap::new();
        let mut loose = Vec::new();
        for update in updates {
            let own = update.response_id.clone().filter(|id| !id.is_empty());
            let of_call = || {
                update
                    .contents
                    .iter()
                    .find_map(|content| match &content.kind {
                        ContentKind::FunctionResult(result) => {
                            let own = result.id.as_ref().and_then(|own| own_calls.get(own));
                            own.or_else(|| calls.get(&result.call_id)).cloned()
                        }
                        _ => None,
                    })
            };
            let Some(id) = own.or_else(of_call) else {
                loose.push(update);
                continue;
            };
            let next = groups.len();
            let place = *places.entry(id).or_insert(next);
            if place == next {
                groups.push(Group::default());
            }
            if let Some(group) = groups.get_mut(place) {
                group.add(update);
            }
        }
        let mut answer = AgentResponse {
            response_id: Some(response_id.into()),
            ..AgentResponse::default()
        };
        for group in groups {
            for response in group.responses()? {
                add(&mut answer, response);
            }
        }
        add(&mut answer, AgentResponse::from_updates(loose)?);
        Ok(answer)
    }
}

fn add(answer: &mut AgentResponse, response: AgentResponse) {
    answer.messages.extend(response.messages);
    if response.finish_reason.is_some() {
        answer.finish_reason = response.finish_reason;
    }
    if let Some(usage) = &response.usage_details {
        let total = answer.usage_details.get_or_insert_default();
        total.add_tracked(usage, &mut answer.unmeasured_usage_counts);
    }
    let key = |time: &Option<String>| time.as_deref().and_then(time::parse);
    if answer.created_at.is_none() || key(&response.created_at) > key(&answer.created_at) {
        answer.created_at = response.created_at.or(answer.created_at.take());
    }
    merge_properties(
        &mut answer.additional_properties,
        response.additional_properties,
        true,
    );
    answer.raw.append(response.raw);
}
