//! Writes what an agent says as items of an answer.

mod ask;
mod call;
pub(crate) mod cite;
mod hosted;
mod message;
mod reasoning;
mod search;
pub(crate) mod text;
pub(crate) mod usage;
mod whole;

use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::types::{
    AgentResponseUpdate, Content, ContentKind, FinishReason, JsonMap, MergeMode, UsageDetails,
    get_property,
};
use agent_framework_foundry::toolbox::ConsentOrigins;
use serde_json::{Value, json};

use crate::answer::{Answer, Held};
use crate::failure::{Failure, Result};
pub(crate) use ask::{APPROVAL_ID, APPROVAL_SESSION, server_label};
pub(crate) use call::{MCP_APPROVAL_ID, QUESTION, native_question};
use call::{OpenCall, OpenMcp};
use cite::Sources;
use message::OpenMessage;
use reasoning::OpenReasoning;
use search::Searches;
use usage::Usage;
pub(crate) use whole::{new_message_id, update_of, updates_of};

const REASON: &str = "_incomplete_reason";
pub(crate) const USAGE: &str = "_foundry_provider_usage";
const FILTERED: &str = "content_filter";
const TOO_LONG: &str = "max_output_tokens";

/// A property of the OpenAI client: `openai.<key>`, or an older name at the top.
pub(crate) fn own<'a>(content: &'a Content, key: &str, older: Option<&str>) -> Option<&'a Value> {
    let properties = &content.additional_properties;
    let value = get_property(properties, "openai", key).filter(|value| !value.is_null());
    value.or_else(|| properties.get(older?))
}

pub(crate) fn own_text<'a>(
    content: &'a Content,
    key: &str,
    older: Option<&str>,
) -> Option<&'a str> {
    let text = own(content, key, older)?.as_str();
    text.filter(|text| !text.is_empty())
}

/// The fields of an item.
fn fields<const N: usize>(fields: [(&str, Value); N]) -> JsonMap {
    let fields = fields.into_iter();
    fields.map(|(key, value)| (key.to_owned(), value)).collect()
}

/// Adds a text to what is there already and gives the new part. A whole new version must begin with the old one, because the caller
/// already has it.
fn join(all: &mut String, text: &str, mode: Option<MergeMode>) -> Result<String> {
    if mode != Some(MergeMode::Replace) {
        all.push_str(text);
        return Ok(text.to_owned());
    }
    let Some(new) = text.strip_prefix(all.as_str()).map(str::to_owned) else {
        return Err(Failure::public(
            "Cannot project a divergent replacement text snapshot onto an append-only Responses stream.",
        ));
    };
    all.push_str(&new);
    Ok(new)
}

/// The item that can still get more.
#[derive(Debug)]
enum Open {
    Message(OpenMessage),
    Reasoning(OpenReasoning),
    Call(OpenCall),
    Mcp(OpenMcp),
}

/// How an update is meant.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Meaning<'a> {
    /// The update is a whole message, so each content is a part of its own.
    pub(crate) is_whole: bool,
    /// Who counts these tokens and has these searches, for example an executor.
    pub(crate) source: Option<&'a str>,
    /// Somebody counted the tokens already.
    pub(crate) is_counted: bool,
    /// The content with the last text of the answer. The pages of the tools go to its end.
    pub(crate) last_text: Option<usize>,
    /// The session of the questions in this update.
    pub(crate) session_id: Option<&'a str>,
    /// The id of the caller for the question in this update. Without it, the id comes from the known ones, or it is new.
    pub(crate) question_id: Option<&'a str>,
}

fn or_damage<T: Default>(read: Result<T>, damage: &mut Result<()>) -> T {
    read.unwrap_or_else(|failure| {
        *damage = Err(failure);
        T::default()
    })
}

/// Writes the contents of an agent into an answer.
#[derive(Debug)]
pub(crate) struct Output {
    pub(crate) answer: Answer,
    origins: ConsentOrigins,
    open: Option<Open>,
    /// The message of the agent that the open item belongs to.
    message_id: Option<String>,
    sources: Sources,
    usage: Usage,
    searches: Searches,
    reason: Option<&'static str>,
    /// Calls without a result, with the names of their tools.
    calls: BTreeMap<String, String>,
    computer_calls: BTreeSet<String>,
    consents: BTreeSet<(String, String)>,
    /// The ids of the caller for the questions of the agent.
    question_ids: BTreeMap<String, String>,
}

impl Output {
    /// Goes on with what the answer has. When its notes are damaged, the second value is an error and the notes do not count.
    pub(crate) fn new(answer: Answer, origins: ConsentOrigins) -> (Self, Result<()>) {
        let mut output = Self {
            origins,
            open: None,
            message_id: None,
            sources: Sources::default(),
            usage: Usage::default(),
            searches: Searches::default(),
            reason: None,
            calls: BTreeMap::new(),
            computer_calls: BTreeSet::new(),
            consents: BTreeSet::new(),
            question_ids: BTreeMap::new(),
            answer,
        };
        let read = output.reload();
        (output, read)
    }

    /// Reads everything again from the items and the notes of the answer.
    fn reload(&mut self) -> Result<()> {
        let mut damage = if self.answer.has_damaged_notes {
            Err(Failure::broken("The saved notes of the host are damaged."))
        } else {
            Ok(())
        };
        let answer = &mut self.answer;
        let saved = answer.notes.get(USAGE).map(read_usage).transpose();
        let saved = or_damage(saved, &mut damage);
        let reason = answer.notes.get(REASON).and_then(Value::as_str);
        let reason = match reason {
            Some(FILTERED) => Some(FILTERED),
            Some(TOO_LONG) => Some(TOO_LONG),
            _ => None,
        };
        let sources = or_damage(Sources::restored(&mut answer.notes), &mut damage);
        let searches = or_damage(Searches::restored(&answer.notes), &mut damage);
        self.reason = reason;
        self.sources = sources;
        self.searches = searches;
        self.usage = Usage::restored(saved);
        self.open = None;
        self.message_id = None;
        self.calls.clear();
        self.computer_calls.clear();
        self.consents.clear();
        self.read_items();
        damage
    }

    /// Goes back to a saved state of the same answer.
    pub(crate) fn go_back_to(
        &mut self,
        saved: JsonMap,
        is_own: impl Fn(&str) -> bool,
    ) -> Result<()> {
        self.answer.go_back_to(saved, is_own);
        self.reload()
    }

    /// Takes away everything since [`Answer::hold`].
    pub(crate) fn undo(&mut self, held: Held) -> Result<()> {
        self.answer.undo(held);
        self.reload()
    }

    /// Goes on with the pages and the files that the answer before this one kept for its last text.
    pub(crate) fn take_sources(&mut self, notes: &JsonMap) -> Result<()> {
        cite::copy_notes(notes, &mut self.answer.notes);
        self.sources = Sources::restored(&mut self.answer.notes)?;
        Ok(())
    }

    /// Writes a value that is no message.
    pub(crate) fn value(&mut self, value: Value) {
        self.close(false);
        let item = fields([
            ("type", json!("structured_outputs")),
            ("id", json!(self.answer.new_id("fco"))),
            ("output", value),
        ]);
        self.answer.put(item, JsonMap::new());
    }

    /// Keeps the tokens until now in the notes, so that they count after a restart.
    pub(crate) fn save_usage(&mut self) {
        if let Some(usage) = self.usage.total() {
            self.answer.notes.insert(USAGE.to_owned(), json!(usage));
        }
    }

    fn read_items(&mut self) {
        for item in self.answer.items().all() {
            let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
            match text("type").as_deref() {
                Some("computer_call") => self.computer_calls.extend(text("call_id")),
                Some("computer_call_output") => {
                    let id = text("call_id").unwrap_or_default();
                    self.computer_calls.remove(&id);
                }
                Some("oauth_consent_request") => {
                    let consent = text("consent_link").zip(text("server_label"));
                    self.consents.extend(consent);
                }
                _ => {}
            }
        }
    }

    /// The tokens until now, in the form of the protocol.
    pub(crate) fn usage(&self) -> Option<Value> {
        self.usage.to_json()
    }

    pub(crate) const fn counts(&mut self) -> &mut Usage {
        &mut self.usage
    }

    /// Why the answer is not complete.
    pub(crate) const fn reason(&self) -> Option<&'static str> {
        self.reason
    }

    /// True when a person must give a consent first.
    pub(crate) fn asks_consent(&self) -> bool {
        !self.consents.is_empty()
    }

    pub(crate) const fn has_open_searches(&self) -> bool {
        self.searches.has_any()
    }

    /// The agent uses its own ids for its questions. The caller knows others.
    pub(crate) fn add_question_ids(&mut self, ids: impl IntoIterator<Item = (String, String)>) {
        self.question_ids.extend(ids);
    }

    /// Keeps why the model stopped.
    pub(crate) fn finish_reason(&mut self, reason: Option<&FinishReason>) {
        let reason = match reason.map(FinishReason::as_str) {
            Some("content_filter") => FILTERED,
            Some("length") if self.reason.is_none() => TOO_LONG,
            _ => return,
        };
        self.reason = Some(reason);
        self.answer.notes.insert(REASON.to_owned(), json!(reason));
    }

    /// Writes one piece of the stream of an agent.
    pub(crate) fn update(
        &mut self,
        update: &AgentResponseUpdate,
        meaning: Meaning<'_>,
    ) -> Result<()> {
        self.finish_reason(update.finish_reason.as_ref());
        for (index, content) in update.contents.iter().enumerate() {
            if meaning.is_counted && content.as_usage().is_some() {
                continue;
            }
            self.add(content, update.message_id.as_deref(), meaning)?;
            if meaning.last_text == Some(index)
                && let Some(Open::Message(message)) = &mut self.open
            {
                message.cite_pages(own(content, "content_index", None).and_then(Value::as_i64));
            }
        }
        Ok(())
    }

    /// Writes one content.
    pub(crate) fn add(
        &mut self,
        content: &Content,
        message_id: Option<&str>,
        meaning: Meaning<'_>,
    ) -> Result<()> {
        match &content.kind {
            ContentKind::Text(text) => self.text(content, &text.text, message_id, meaning.is_whole),
            ContentKind::Reasoning(reasoning) => self.reasoning(content, reasoning),
            ContentKind::FunctionCall(call) => self.call(content, call),
            ContentKind::FunctionResult(result) => {
                self.result(content, result);
                Ok(())
            }
            ContentKind::McpCall(call) => self.mcp_call(content, call),
            ContentKind::McpResult(result) => {
                self.mcp_result(result);
                Ok(())
            }
            ContentKind::Usage(usage) => {
                let counts = &usage.usage_details;
                self.usage.add(counts, content.merge_mode, meaning.source);
                Ok(())
            }
            ContentKind::ApprovalRequest(request) => self.question(content, request, meaning),
            ContentKind::ConsentRequest(request) => self.consent(content, request),
            ContentKind::SearchCall(call) if search::is_known(&call.tool_name) => {
                self.search_call(content, call, meaning.source)
            }
            ContentKind::SearchResult(result) if search::is_known(&result.tool_name) => {
                self.search_result(content, result, meaning.source);
                Ok(())
            }
            _ => self.hosted(content),
        }
    }

    /// Ends the open item. `is_last` says that this is the end of the answer.
    pub(crate) fn close(&mut self, is_last: bool) {
        match self.open.take() {
            Some(Open::Message(message)) => self.close_message(message, is_last),
            Some(Open::Reasoning(reasoning)) => self.close_reasoning(&reasoning),
            Some(Open::Call(call)) => self.close_call(&call),
            Some(Open::Mcp(call)) => self.close_mcp(&call, None),
            None => {}
        }
        self.message_id = None;
    }

    /// Ends the open item and writes the searches that never got a result.
    pub(crate) fn close_all(&mut self, is_last: bool) {
        self.close(is_last);
        self.close_searches();
    }

    /// Keeps the pages of a result that the caller of the host does not see.
    pub(crate) fn add_pages(&mut self, content: &Content) {
        if let Some(result) = content.as_function_result() {
            let notes = &mut self.answer.notes;
            self.sources.add_pages(content, result, notes);
        }
    }

    /// Forgets the citations that no text used.
    pub(crate) fn drop_sources(&mut self) {
        self.sources.clear(&mut self.answer.notes);
    }
}

/// Reads saved counts. The store has only what this host wrote.
pub(crate) fn read_usage(saved: &Value) -> Result<UsageDetails> {
    let wrong = || Failure::broken("The persisted provider usage is invalid.");
    let counts = saved.as_object().ok_or_else(wrong)?;
    let mut usage = UsageDetails::new();
    for (name, count) in counts {
        let count = match count {
            Value::Null => None,
            count => Some(count.as_i64().ok_or_else(wrong)?),
        };
        usage.set(name.clone(), count);
    }
    Ok(usage)
}
