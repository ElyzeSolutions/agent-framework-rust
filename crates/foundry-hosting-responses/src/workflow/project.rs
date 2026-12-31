//! Writes the events of a workflow as items of the answer.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContentKind, Message,
};
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::public_output;
use agent_framework_workflows::{DataType, DataValue, RequestInfo, WorkflowData, WorkflowEvent};
use serde_json::{Value, json};

use super::replies::{approval_of, native_id};
use crate::failure::{Failure, Result};
use crate::output::{Meaning, Output, new_message_id, update_of, updates_of};

/// The name of the function call for a question of the program.
const ASK: &str = "request_info";
/// The name of the events of an executor that belong to the answer.
const DATA: &str = "data";

/// The value when it is exactly of this type. JSON without a type could look like any message.
pub(super) fn exact<T: WorkflowData>(data: &DataValue) -> Option<T> {
    let is_same = *data.data_type() == T::data_type();
    is_same.then(|| data.get()).flatten()
}

/// Something that waits until the state of its round is saved.
pub(super) enum Step {
    /// The executor finished, so its next tokens are a new count.
    Closed(Arc<str>),
    /// The words of an agent.
    Said {
        source: Arc<str>,
        /// It is an output of the workflow, and not only of a step in the middle.
        is_output: bool,
        updates: Vec<AgentResponseUpdate>,
        /// Each update is a whole message.
        is_whole: bool,
    },
    /// Another output.
    Value(DataValue),
    Asked(RequestInfo),
}

impl Step {
    /// The step for an event. The caller does not see each other event.
    pub(super) fn of(event: WorkflowEvent) -> Option<Self> {
        let (source, data, is_output) = match event {
            WorkflowEvent::Output { executor_id, data } => (executor_id, data, true),
            WorkflowEvent::Intermediate { executor_id, data } => (executor_id, data, false),
            WorkflowEvent::Custom {
                name,
                executor_id,
                data,
            } if name == DATA => (executor_id, data, false),
            WorkflowEvent::ExecutorCompleted { executor_id, .. }
            | WorkflowEvent::ExecutorFailed { executor_id, .. } => {
                return Some(Self::Closed(executor_id));
            }
            WorkflowEvent::Request(question) => return Some(Self::Asked(question)),
            _ => return None,
        };
        Some(match said(&data) {
            Some((updates, is_whole)) => Self::Said {
                source,
                is_output,
                updates,
                is_whole,
            },
            None => Self::Value(data),
        })
    }
}

/// The words in an output, and whether they are whole messages.
fn said(data: &DataValue) -> Option<(Vec<AgentResponseUpdate>, bool)> {
    if let Some(response) = exact::<AgentResponse>(data) {
        return Some((updates_of(response), true));
    }
    if let Some(update) = exact::<AgentResponseUpdate>(data) {
        return Some((vec![update], false));
    }
    let messages = exact::<Message>(data).map(|message| vec![message]);
    let messages = messages.or_else(|| exact(data).filter(|all: &Vec<Message>| !all.is_empty()));
    if let Some(messages) = messages {
        return Some((messages.into_iter().map(update_of).collect(), true));
    }
    let content = exact::<Content>(data).or_else(|| text_of(data).map(Content::text))?;
    let update = AgentResponseUpdate {
        message_id: Some(new_message_id()),
        ..AgentResponseUpdate::new(vec![content])
    };
    Some((vec![update], false))
}

fn text_of(data: &DataValue) -> Option<String> {
    let kind = data.data_type();
    (*kind == String::data_type() || *kind == DataType::Any).then_some(())?;
    match data.to_json() {
        Ok(Value::String(text)) => Some(text),
        _ => None,
    }
}

/// The place of the last text of the model that is not a refusal.
fn last_text(updates: &[AgentResponseUpdate]) -> Option<(usize, usize)> {
    let is_text =
        |it: &Content| it.as_text().is_some_and(|text| !text.is_empty()) && !it.is_refusal();
    let mut places = updates.iter().enumerate().rev();
    places.find_map(|(update, it)| Some((update, it.contents.iter().rposition(is_text)?)))
}

/// Counts the tokens of steps that the caller never sees, because the turn failed.
pub(super) fn count(steps: &[Step], output: &mut Output) {
    for step in steps {
        match step {
            Step::Closed(source) => output.counts().close_source(Some(source)),
            Step::Said {
                source, updates, ..
            } => {
                for content in updates.iter().flat_map(|update| &update.contents) {
                    if let ContentKind::Usage(usage) = &content.kind {
                        let (counts, mode) = (&usage.usage_details, content.merge_mode);
                        output.counts().add(counts, mode, Some(source));
                    }
                }
            }
            Step::Value(_) | Step::Asked(_) => {}
        }
    }
}

/// Writes the steps of one round.
pub(super) struct Projection<'a> {
    pub(super) output: &'a mut Output,
    pub(super) origins: &'a ConsentOrigins,
    /// The questions that are open in the checkpoint of this round.
    pub(super) pending: &'a BTreeMap<String, RequestInfo>,
    /// The id at the workflow for each id that the caller got.
    pub(super) ids: BTreeMap<String, String>,
}

impl Projection<'_> {
    /// `is_final` says that nothing comes after these steps.
    pub(super) fn write(&mut self, steps: &[Step], is_final: bool) -> Result<()> {
        let is_text = |step: &Step| matches!(step, Step::Said { is_output: true, updates, .. } if last_text(updates).is_some());
        let last = is_final.then(|| steps.iter().rposition(is_text)).flatten();
        if last.is_some() {
            // The last text can come before the result with the pages, for example from two executors at the same time.
            for step in steps {
                if let Step::Said { updates, .. } = step {
                    let contents = updates.iter().flat_map(|update| &update.contents);
                    contents.for_each(|content| self.output.add_pages(content));
                }
            }
        }
        for (index, step) in steps.iter().enumerate() {
            let is_last = last == Some(index);
            match step {
                Step::Closed(source) => self.output.counts().close_source(Some(source)),
                Step::Value(data) => self.output.value(self.public(data)?),
                Step::Asked(question) => self.ask(question)?,
                Step::Said {
                    source,
                    updates,
                    is_whole,
                    ..
                } => self.say(source, updates, *is_whole, is_last)?,
            }
            if is_last {
                self.output.close(true);
            }
        }
        Ok(())
    }

    fn public(&self, data: &DataValue) -> Result<Value> {
        Ok(public_output(data, |link| self.origins.allows(link))?)
    }

    fn say(
        &mut self,
        source: &str,
        updates: &[AgentResponseUpdate],
        is_whole: bool,
        is_last: bool,
    ) -> Result<()> {
        let mut contents = updates.iter().flat_map(|update| &update.contents);
        if contents.any(|content| content.as_approval_request().is_some()) {
            // Only a question of the checkpoint can get an answer.
            return Err(no_question());
        }
        let last = is_last.then(|| last_text(updates)).flatten();
        for (index, update) in updates.iter().enumerate() {
            let last = last.filter(|(place, _)| *place == index);
            let meaning = Meaning {
                is_whole,
                source: Some(source),
                last_text: last.map(|(_, content)| content),
                ..Meaning::default()
            };
            self.output.update(update, meaning)?;
        }
        Ok(())
    }

    fn ask(&mut self, question: &RequestInfo) -> Result<()> {
        if let Some(approval) = approval_of(question) {
            return self.ask_approval(question, approval);
        }
        let id = self.output.answer.new_id("call");
        let asked = exact::<Content>(&question.data);
        let mut contents = Vec::with_capacity(2);
        match asked {
            Some(mut content) if content.as_function_call().is_some() => {
                if let Some(call) = content.as_function_call_mut() {
                    call.call_id.clone_from(&id);
                }
                contents.push(content);
            }
            Some(mut content) if content.as_computer_call().is_some() => {
                if let Some(call) = content.as_computer_call_mut() {
                    call.call_id.clone_from(&id);
                }
                contents.push(content);
            }
            asked => {
                let request = self.public(&question.data)?;
                let is_consent =
                    |content: &Content| matches!(content.kind, ContentKind::ConsentRequest(_));
                contents.extend(asked.filter(is_consent));
                let arguments = json!({"request_id": id, "request": request});
                contents.push(Content::function_call(
                    id.as_str(),
                    ASK,
                    arguments.to_string(),
                ));
            }
        }
        self.ids.insert(id, question.request_id.clone());
        for content in contents {
            let update = AgentResponseUpdate::new(vec![content]);
            self.output.update(&update, Meaning::default())?;
        }
        Ok(())
    }

    /// The caller gets a new id. An answer to it can only mean this question.
    fn ask_approval(&mut self, question: &RequestInfo, approval: Content) -> Result<()> {
        let native = native_id(&approval).map(str::to_owned);
        let is_same = |other: &&RequestInfo| {
            let other = approval_of(other);
            other.is_some_and(|other| native_id(&other) == native.as_deref())
        };
        let is_open = self.pending.contains_key(&question.request_id);
        let is_known = self.ids.values().any(|known| *known == question.request_id);
        if !is_open || is_known || self.pending.values().filter(is_same).count() != 1 {
            return Err(no_question());
        }
        let id = self.output.answer.new_id("mcpr");
        self.ids.insert(id.clone(), question.request_id.clone());
        let update = AgentResponseUpdate::new(vec![approval]);
        let meaning = Meaning {
            question_id: Some(&id),
            ..Meaning::default()
        };
        self.output.update(&update, meaning)
    }
}

fn no_question() -> Failure {
    Failure::public("Approval output must match one unique request in the exact pause checkpoint.")
}
