//! Turns one event into one update.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::types::{
    ChatResponseUpdate, Content, ContinuationToken, ErrorKind, FinishReason, FunctionCall, JsonMap,
    MergeMode, OperationState, Raw, Result, Role,
};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};

use super::AnswerContext;
use super::calls::{code_part, partial_image};
use super::citations::search_addresses;
use super::errors::{Interrupted, body_value, failed, read_error, unreadable};
use super::items::Items;
use super::json::{Fields, Props, RawJson, is_said, take_text};
use super::lifecycle::{ItemType, Reply, Stage, token};
use super::repair::or_absent;
use super::stream::End;
use super::text::{Thought, reasoning_part};
use super::texts::Texts;
use super::thoughts::Thoughts;

/// Reads the events of one answer in their order. It keeps nothing for another answer.
pub(super) struct Parser {
    context: AnswerContext,
    /// The model that the service names in a header. It wins over all other names.
    served_model: Option<String>,
    items: Items,
    /// The function calls by the place of their item. The events of their arguments do not have the name.
    calls: HashMap<i64, KnownCall>,
    texts: Texts,
    thoughts: Thoughts,
    /// The addresses of all documents that Azure AI Search found. A document without an address keeps its place.
    pub(super) addresses: Vec<Option<String>>,
    /// The searches with their addresses in the list. The service can send one output two times.
    searches: HashSet<String>,
    response_id: Option<String>,
    items_from: ItemsFrom,
    /// The work goes on without this stream. So each update says where another stream can go on.
    is_background: bool,
    events: usize,
    end: End,
    /// Why the answer ended, for the question if its calls may run.
    pub(super) end_reason: Option<FinishReason>,
}

/// Which events bring the items of the answer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ItemsFrom {
    /// No item came. `true`: another stream can have brought the items before.
    Nothing(bool),
    /// Events of their own.
    Events,
    /// The event of an answer that was complete already. It has all of them.
    Answer,
}

struct KnownCall {
    call_id: String,
    name: String,
    namespace: Option<String>,
    /// The letters of its arguments that are out.
    arguments: String,
}

/// The fields that decide how an event is read. The rest is skipped.
#[derive(Deserialize)]
struct Head<'a> {
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(borrow)]
    response: Option<&'a RawValue>,
    error: Option<Value>,
    #[serde(default, deserialize_with = "or_absent")]
    sequence_number: Option<u64>,
}

impl Parser {
    pub(super) fn new(context: AnswerContext) -> Self {
        let items = Items::new(&context);
        Self {
            served_model: context.served_model(),
            items,
            calls: HashMap::new(),
            texts: Texts::default(),
            thoughts: Thoughts::default(),
            addresses: Vec::new(),
            searches: HashSet::new(),
            response_id: context.continues.clone(),
            is_background: context.continues.is_some(),
            items_from: ItemsFrom::Nothing(context.continues.is_some()),
            events: 0,
            end: End::Open,
            end_reason: None,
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
                failed(read_error(&body_value(json.as_bytes())))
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
                return Err(failed(read_error(&event)));
            }
            "response.created" => {
                if matches!(self.items_from, ItemsFrom::Nothing(_)) {
                    self.items_from = ItemsFrom::Nothing(false);
                }
                self.lifecycle(head.response, kind, Stage::Created, &mut update)?;
            }
            "response.in_progress" | "response.queued" => {
                self.lifecycle(head.response, kind, Stage::Running, &mut update)?;
            }
            "response.completed"
            | "response.incomplete"
            | "response.failed"
            | "response.cancelled" => {
                self.lifecycle(head.response, kind, Stage::Ended, &mut update)?;
            }
            _ if has_contents(kind) && self.items_from == ItemsFrom::Answer => {}
            _ if has_contents(kind) => {
                self.items_from = ItemsFrom::Events;
                let mut event: Value = json.parse()?;
                self.contents(kind, &mut event, &mut update)?;
            }
            _ if is_progress(kind) => {}
            _ => tracing::debug!(kind, "an event without contents"),
        }
        if let Some(number) = head.sequence_number {
            self.set_position(number, &mut update);
        }
        Ok(update)
    }

    /// Says in the token after which event another stream goes on.
    fn set_position(&self, number: u64, update: &mut ChatResponseUpdate) {
        if self.is_background && self.end == End::Open && update.continuation_token.is_none() {
            update.continuation_token = self.response_id.as_deref().map(token);
        }
        if let Some(ContinuationToken(token)) = &mut update.continuation_token {
            token.insert("sequence_number".to_owned(), number.into());
        }
    }

    fn lifecycle(
        &mut self,
        response: Option<&RawValue>,
        kind: &str,
        stage: Stage,
        update: &mut ChatResponseUpdate,
    ) -> Result<()> {
        let text = response.map_or("{}", RawValue::get);
        let reply: Reply<ItemType> = serde_json::from_str(text).map_err(unreadable)?;
        self.is_background |= reply.background == Some(true);
        let event = kind.strip_prefix("response.");
        let reason = reply.end_reason(event.filter(|_| stage == Stage::Ended));
        let (store, headers) = (self.context.store, &self.context.headers);
        let has_items = reply.output.as_ref().is_some_and(|items| !items.is_empty());
        reply.describe(update, stage, store, headers);
        if update.response_id.is_some() {
            self.response_id.clone_from(&update.response_id);
        }
        self.end_reason =
            reason.filter(|_| update.operation_state == Some(OperationState::Terminal));
        if stage == Stage::Ended {
            self.end = End::Reached;
        } else if update.operation_state == Some(OperationState::Terminal) {
            self.end = End::Known;
        }
        let is_missing = self.items_from == ItemsFrom::Nothing(false);
        if self.end != End::Open && has_items && is_missing {
            let reply: Reply<Value> = serde_json::from_str(text).map_err(unreadable)?;
            self.items_from = ItemsFrom::Answer;
            self.all_items(reply.output.unwrap_or_default(), update)?;
        }
        Ok(())
    }

    /// The items of an answer that was complete in one event, for example an old one. A reader gets them as if each one had its own
    /// events.
    fn all_items(&mut self, items: Vec<Value>, update: &mut ChatResponseUpdate) -> Result<()> {
        let counts = std::mem::take(&mut update.contents);
        for (place, item) in items.into_iter().enumerate() {
            for step in ["response.output_item.added", "response.output_item.done"] {
                let mut event = json!({"output_index": place, "item": item.clone()});
                let mut part = ChatResponseUpdate::default();
                self.contents(step, &mut event, &mut part)?;
                update.contents.append(&mut part.contents);
                update.message_id = update.message_id.take().or(part.message_id);
                update.phase = update.phase.take().or(part.phase);
            }
        }
        update.contents.extend(counts);
        Ok(())
    }

    fn contents(
        &mut self,
        kind: &str,
        event: &mut Value,
        update: &mut ChatResponseUpdate,
    ) -> Result<()> {
        match kind {
            "response.output_item.added" => {
                let item = take_item(event);
                self.note(event, &item, false);
                match item.kind() {
                    "message" => self.texts.started(event, &item),
                    "reasoning" => update.contents = self.thoughts.started(event, &item),
                    _ => update.contents = self.items.started(&item, event.number("output_index")),
                }
            }
            "response.output_item.done" => {
                let item = take_item(event);
                match item.kind() {
                    "message" => self.texts.message_ended(event, &item).fill(update),
                    "reasoning" => update.contents = self.thoughts.ended(event, &item),
                    "function_call" if self.has_call(event, &item) => {}
                    _ => {
                        self.note(event, &item, true);
                        update.contents = self.items.ended(&item, event.number("output_index"))?;
                    }
                }
            }
            "response.output_text.delta" => self.texts.letters(event, false).fill(update),
            "response.output_text.done" => self.texts.ended(event, false).fill(update),
            "response.refusal.delta" => self.texts.letters(event, true).fill(update),
            "response.refusal.done" => self.texts.ended(event, true).fill(update),
            "response.content_part.added" => self.texts.part_started(event).fill(update),
            "response.content_part.done" => self.texts.part_ended(event).fill(update),
            "response.output_text.annotation.added" => self.texts.citation(event).fill(update),
            "response.image_generation_call.partial_image" => {
                update.contents = partial_image(event).into();
            }
            _ if kind.starts_with(SEARCH_OUTPUT) => {
                self.search(event.text("item_id"), event.number("output_index"), event);
            }
            _ => update.contents = self.piece(kind, event).into_iter().collect(),
        }
        let logprobs = event.field("logprobs");
        let part = event
            .field("part")
            .filter(|_| kind == "response.content_part.added");
        let logprobs = logprobs.or_else(|| part?.field("logprobs"));
        if let Some(logprobs) = logprobs.filter(|value| is_said(value)) {
            let logprobs = ("logprobs".to_owned(), logprobs.clone());
            update.additional_properties = Some(JsonMap::from_iter([logprobs]));
        }
        Ok(())
    }

    /// A piece of a reasoning, of code or of arguments: the next letters (`delta`), or all of them (`done`).
    fn piece(&mut self, kind: &str, event: &mut Value) -> Option<Content> {
        let (name, step) = kind.strip_prefix("response.")?.rsplit_once('.')?;
        let (mode, field) = match (step, name) {
            ("delta", _) => (MergeMode::Append, "delta"),
            (_, "function_call_arguments") => (MergeMode::Replace, "arguments"),
            (_, "code_interpreter_call_code") => (MergeMode::Replace, "code"),
            _ => (MergeMode::Replace, "text"),
        };
        let text = take_text(event, field);
        Some(match name {
            "reasoning_text" => self.thought(text, mode, Thought::Full, event),
            "reasoning_summary_text" => self.thought(text, mode, Thought::Summary, event),
            "code_interpreter_call_code" => code_part(event, text, mode),
            _ => self.arguments(event, text, mode)?,
        })
    }

    fn thought(&mut self, text: String, mode: MergeMode, kind: Thought, event: &Value) -> Content {
        self.thoughts.piece(event, kind, &text, mode);
        reasoning_part(text, mode, kind, event)
    }

    /// Letters of the arguments of a function call.
    fn arguments(&mut self, event: &Value, text: String, mode: MergeMode) -> Option<Content> {
        let place = event.number("output_index")?;
        let known = self.calls.get_mut(&place)?;
        if mode == MergeMode::Replace {
            known.arguments.clear();
        }
        known.arguments.push_str(&text);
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

    /// True when a reader has all arguments of this call. Some services send the rest of them only at its end.
    fn has_call(&self, event: &Value, item: &Value) -> bool {
        let place = event.number("output_index");
        let known = place.and_then(|place| self.calls.get(&place));
        known.is_some_and(|known| {
            let whole = item.filled("arguments").unwrap_or(&known.arguments);
            let is_out = !known.arguments.is_empty() && known.arguments == whole;
            is_out && item.text("call_id") == Some(known.call_id.as_str())
        })
    }

    /// Keeps what later events need of an item. A whole call comes with its arguments.
    fn note(&mut self, event: &Value, item: &Value, is_whole: bool) {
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
                    let arguments = item.text("arguments").filter(|_| is_whole);
                    let arguments = arguments.unwrap_or_default();
                    let call = KnownCall {
                        call_id,
                        name,
                        namespace,
                        arguments: arguments.to_owned(),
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
