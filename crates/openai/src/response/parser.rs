//! Turns one event into one update.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::types::{
    Annotation, ChatResponseUpdate, Content, ErrorKind, FunctionCall, JsonMap, MergeMode,
    OperationState, Raw, Result, Role,
};
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;

use super::AnswerContext;
use super::calls::{code_part, partial_image};
use super::citations::search_addresses;
use super::errors::{Interrupted, ServiceError, body_value, failed, unreadable};
use super::items::Items;
use super::json::{Fields, Props, RawJson, is_said, take_text};
use super::lifecycle::{ItemType, Reply, Stage};
use super::text::{
    Place, Thought, annotation, citations, reasoning_part, refusal, text_part, unknown_part,
};

/// Reads the events of one answer in their order. It keeps nothing for another answer.
pub(super) struct Parser {
    context: AnswerContext,
    /// The model that the service names in a header. It wins over all other names.
    served_model: Option<String>,
    items: Items,
    /// The function calls by the place of their item. The events of their arguments do not have the name.
    calls: HashMap<i64, KnownCall>,
    /// The citations that are out already: message, part, number.
    cited: HashSet<(String, i64, i64)>,
    /// The addresses of all documents that Azure AI Search found.
    pub(super) addresses: Vec<String>,
    /// The searches with their addresses in the list. The service can send one output two times.
    searches: HashSet<String>,
    response_id: Option<String>,
    events: usize,
    end: End,
}

/// How far the answer is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// More must come.
    Open,
    /// The first event says that the work ended before. Its events can still come.
    Known,
    /// The last event came.
    Reached,
}

struct KnownCall {
    call_id: String,
    name: String,
    namespace: Option<String>,
}

/// The fields that decide how an event is read. The rest is skipped.
#[derive(Deserialize)]
struct Head<'a> {
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(borrow)]
    response: Option<&'a RawValue>,
    error: Option<Value>,
}

impl Parser {
    pub(super) fn new(context: AnswerContext) -> Self {
        let items = Items::new(&context);
        Self {
            served_model: context.served_model(),
            items,
            calls: HashMap::new(),
            cited: HashSet::new(),
            addresses: Vec::new(),
            searches: HashSet::new(),
            response_id: context.continues.clone(),
            events: 0,
            end: End::Open,
            context,
        }
    }

    pub(super) fn end(&self) -> End {
        self.end
    }

    /// What to say when the body ends here.
    pub(super) fn interrupted(&self) -> Interrupted {
        Interrupted {
            response_id: self.response_id.clone(),
            events: self.events,
        }
    }

    /// Reads one event. `name` is its name outside of the JSON.
    ///
    /// # Errors
    ///
    /// The event is an error of the service, or it is not readable.
    pub(super) fn read(&mut self, json: &RawJson, name: &str) -> Result<ChatResponseUpdate> {
        let result = json.tolerant(|json| Ok((self.event(json, name)?, json.clone())));
        let (mut update, json) = result.map_err(|error| {
            // The text of a gateway is better than what is wrong with its form.
            let is_text = name == "error" && error.kind() == ErrorKind::ChatClientInvalidResponse;
            if is_text {
                failed(ServiceError::read(&body_value(json.as_bytes())))
            } else {
                error
            }
        })?;
        if self.served_model.is_some() {
            update.model.clone_from(&self.served_model);
        }
        if let Some(hook) = &self.context.hook {
            hook.update(&json, &mut update)?;
        }
        self.events += 1;
        Ok(update)
    }

    fn event(&mut self, json: &RawJson, name: &str) -> Result<ChatResponseUpdate> {
        let mut update = ChatResponseUpdate {
            role: Some(Role::ASSISTANT),
            operation_state: Some(OperationState::InProgress),
            model: self.context.model.clone(),
            raw: Raw::new(json.clone()),
            ..ChatResponseUpdate::default()
        };
        let head: Head<'_> = json.parse()?;
        let kind = head.kind.as_deref().unwrap_or(name);
        // Some services put the error one level deeper than the documentation says.
        let has_error = head.error.as_ref().is_some_and(is_said);
        match kind {
            _ if has_error || kind == "error" => {
                let event: Value = json.parse()?;
                return Err(failed(ServiceError::read(&event)));
            }
            "response.created" => self.lifecycle(head.response, Stage::Created, &mut update)?,
            "response.in_progress" | "response.queued" => {
                self.lifecycle(head.response, Stage::Running, &mut update)?;
            }
            "response.completed"
            | "response.incomplete"
            | "response.failed"
            | "response.cancelled" => {
                self.lifecycle(head.response, Stage::Ended, &mut update)?;
            }
            _ if has_contents(kind) => {
                let mut event: Value = json.parse()?;
                self.contents(kind, &mut event, &mut update)?;
            }
            _ if is_progress(kind) => {}
            _ => tracing::debug!(kind, "an event without contents"),
        }
        Ok(update)
    }

    fn lifecycle(
        &mut self,
        response: Option<&RawValue>,
        stage: Stage,
        update: &mut ChatResponseUpdate,
    ) -> Result<()> {
        let text = response.map_or("{}", RawValue::get);
        let reply: Reply<ItemType> = serde_json::from_str(text).map_err(unreadable)?;
        let (store, headers) = (self.context.store, &self.context.headers);
        reply.describe(update, stage, store, headers);
        if update.response_id.is_some() {
            self.response_id.clone_from(&update.response_id);
        }
        if stage == Stage::Ended {
            self.end = End::Reached;
        } else if update.operation_state == Some(OperationState::Terminal) {
            self.end = End::Known;
        }
        Ok(())
    }

    fn contents(
        &mut self,
        kind: &str,
        event: &mut Value,
        update: &mut ChatResponseUpdate,
    ) -> Result<()> {
        let mut item_id = event.name("item_id");
        update.contents = match kind {
            "response.output_item.added" => {
                let item = take_item(event);
                self.note(event, &item);
                self.items.started(&item, event.number("output_index"))
            }
            "response.output_item.done" => {
                let item = take_item(event);
                item_id = item.name("id");
                self.note(event, &item);
                if item.kind() == "message" {
                    self.message_citations(&item, event.number("output_index"))
                } else {
                    self.items.ended(&item, event.number("output_index"))?
                }
            }
            "response.content_part.added" | "response.content_part.done" => {
                self.part(event, kind == "response.content_part.added")
            }
            "response.output_text.annotation.added" => {
                let place = Place::of(event);
                let number = event.number("annotation_index").unwrap_or_default();
                let notes = event.field("annotation").map(std::slice::from_ref);
                let notes = self.new_citations(notes.unwrap_or_default(), place, number);
                notes
                    .map(|notes| citations(notes, place))
                    .into_iter()
                    .collect()
            }
            "response.image_generation_call.partial_image" => partial_image(event).into(),
            _ if kind.starts_with(SEARCH_OUTPUT) => {
                self.search(event.text("item_id"), event.number("output_index"), event);
                Vec::new()
            }
            _ => self.piece(kind, event).into_iter().collect(),
        };
        let logprobs = event.field("logprobs");
        let part = event
            .field("part")
            .filter(|_| kind == "response.content_part.added");
        let logprobs = logprobs.or_else(|| part?.field("logprobs"));
        if let Some(logprobs) = logprobs.filter(|value| is_said(value)) {
            let logprobs = ("logprobs".to_owned(), logprobs.clone());
            update.additional_properties = Some(JsonMap::from_iter([logprobs]));
        }
        // Reasoning and calls have no message id. So they join the message that is open.
        if update
            .contents
            .iter()
            .any(|content| content.as_text().is_some())
        {
            update.message_id = item_id;
        }
        Ok(())
    }

    /// A piece of a text, of a reasoning, of code or of arguments: the next letters (`delta`), or all of them (`done`).
    fn piece(&self, kind: &str, event: &mut Value) -> Option<Content> {
        let (name, step) = kind.strip_prefix("response.")?.rsplit_once('.')?;
        let (mode, field) = match (step, name) {
            ("delta", _) => (MergeMode::Append, "delta"),
            (_, "refusal") => (MergeMode::Replace, "refusal"),
            (_, "function_call_arguments") => (MergeMode::Replace, "arguments"),
            (_, "code_interpreter_call_code") => (MergeMode::Replace, "code"),
            _ => (MergeMode::Replace, "text"),
        };
        let text = take_text(event, field);
        Some(match name {
            "output_text" => text_part(text, mode, Place::of(event), event.field("logprobs")),
            "refusal" => refusal(text_part(text, mode, Place::of(event), None)),
            "reasoning_text" => reasoning_part(text, mode, Thought::Full, event),
            "reasoning_summary_text" => reasoning_part(text, mode, Thought::Summary, event),
            "code_interpreter_call_code" => code_part(event, text, mode),
            _ => self.arguments(event, text, mode)?,
        })
    }

    /// Letters of the arguments of a function call.
    fn arguments(&self, event: &Value, text: String, mode: MergeMode) -> Option<Content> {
        let place = event.number("output_index")?;
        let known = self.calls.get(&place)?;
        let call = FunctionCall {
            informational_only: self.items.is_local_shell(&known.name),
            ..FunctionCall::new(&*known.call_id, &*known.name, text)
        };
        let mut content = Content::from(call).with_merge_mode(mode);
        content.additional_properties = Props::default()
            .both("output_index", place)
            .ours("item_id", event.text("item_id"))
            .ours("namespace", known.namespace.clone())
            .flat("fc_id", event.text("item_id"))
            .build();
        Some(content)
    }

    /// Keeps what later events need of an item.
    fn note(&mut self, event: &Value, item: &Value) {
        match item.kind() {
            "function_call" => {
                let place = event.number("output_index");
                let names = (item.name("call_id"), item.name("name"));
                // The item before it at this place must not get the arguments of this one.
                if let Some(place) = place {
                    self.calls.remove(&place);
                }
                if let (Some(place), (Some(call_id), Some(name))) = (place, names) {
                    let namespace = item.name("namespace");
                    let call = KnownCall {
                        call_id,
                        name,
                        namespace,
                    };
                    self.calls.insert(place, call);
                }
            }
            "azure_ai_search_call_output" => {
                self.search(item.text("id"), event.number("output_index"), item);
            }
            _ => {}
        }
    }

    /// Keeps the addresses of a search one time. Their number is their place in the list of all searches.
    fn search(&mut self, id: Option<&str>, output: Option<i64>, source: &Value) {
        let addresses = source.field("output").map(search_addresses);
        let addresses = addresses.unwrap_or_default();
        if addresses.is_empty() {
            return;
        }
        // Without an id, the same list at the same place is the same search.
        let id = id.filter(|id| !id.is_empty()).map(str::to_owned);
        if self
            .searches
            .insert(id.unwrap_or_else(|| format!("{output:?} {addresses:?}")))
        {
            self.addresses.extend(addresses);
        }
    }

    /// A part of a message starts or ends. Its text comes in events of its own, so the end brings only citations.
    fn part(&mut self, event: &Value, starts: bool) -> Vec<Content> {
        let place = Place::of(event);
        let part = event.field("part").unwrap_or(&Value::Null);
        match part.kind() {
            "output_text" => {
                let notes = self.new_citations(part.list("annotations"), place, 0);
                if !starts {
                    return notes
                        .map(|notes| citations(notes, place))
                        .into_iter()
                        .collect();
                }
                let text = part.text("text").unwrap_or_default().to_owned();
                let logprobs = part.field("logprobs");
                let mut content = text_part(text, MergeMode::Append, place, logprobs);
                content.annotations = notes;
                vec![content]
            }
            "refusal" if starts => {
                let text = part.text("refusal").unwrap_or_default().to_owned();
                vec![refusal(text_part(text, MergeMode::Append, place, None))]
            }
            // The text of a reasoning comes in events of its own.
            "" | "refusal" | "reasoning_text" | "summary_text" => Vec::new(),
            _ if starts => Vec::new(),
            _ => vec![unknown_part(part)],
        }
    }

    fn message_citations(&mut self, item: &Value, output: Option<i64>) -> Vec<Content> {
        let parts = (0..).zip(item.list("content"));
        let parts = parts.filter(|(_, part)| part.kind() == "output_text");
        let contents = parts.filter_map(|(index, part)| {
            let place = Place {
                item_id: item.text("id"),
                index: Some(index),
                output,
            };
            let notes = self.new_citations(part.list("annotations"), place, 0)?;
            Some(citations(notes, place))
        });
        contents.collect()
    }

    /// The citations that no event brought before. The service can send each one three times.
    ///
    /// The place decides and not the source, because a text can cite one source two times.
    fn new_citations(
        &mut self,
        notes: &[Value],
        place: Place<'_>,
        first: i64,
    ) -> Option<Vec<Annotation>> {
        let id = place.item_id.filter(|id| !id.is_empty());
        let mut found = Vec::new();
        for (number, note) in (first..).zip(notes) {
            // A service can leave the id of the message out. Then the source must be the same too, so that no citation is lost.
            let id = id.map(str::to_owned);
            let id = id.or_else(|| Some(format!("{} {note}", place.output?)));
            let key = id.zip(place.index).map(|(id, index)| (id, index, number));
            if key.as_ref().is_some_and(|key| self.cited.contains(key)) {
                continue;
            }
            if let Some(note) = annotation(note, Some(number)) {
                found.push(note);
                self.cited.extend(key);
            }
        }
        (!found.is_empty()).then_some(found)
    }
}

const SEARCH_OUTPUT: &str = "response.azure_ai_search_call_output.";

/// The events that bring contents, or something that a later content needs.
fn has_contents(kind: &str) -> bool {
    matches!(
        kind,
        "response.output_item.added"
            | "response.output_item.done"
            | "response.content_part.added"
            | "response.content_part.done"
            | "response.output_text.delta"
            | "response.output_text.done"
            | "response.output_text.annotation.added"
            | "response.refusal.delta"
            | "response.refusal.done"
            | "response.reasoning_text.delta"
            | "response.reasoning_text.done"
            | "response.reasoning_summary_text.delta"
            | "response.reasoning_summary_text.done"
            | "response.function_call_arguments.delta"
            | "response.function_call_arguments.done"
            | "response.code_interpreter_call_code.delta"
            | "response.code_interpreter_call_code.done"
            | "response.image_generation_call.partial_image"
    ) || kind.starts_with(SEARCH_OUTPUT)
}

/// The known events that only say that a search goes on.
fn is_progress(kind: &str) -> bool {
    let steps = ["response.web_search_call.", "response.file_search_call."];
    steps.iter().any(|step| kind.starts_with(step))
}

/// Takes the item out of its event. Contents share it.
fn take_item(event: &mut Value) -> Arc<Value> {
    Arc::new(event.get_mut("item").map_or_default(Value::take))
}
