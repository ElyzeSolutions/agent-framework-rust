//! Messages become the list `input` of the request.

use std::collections::hash_map::{Entry as Slot, HashMap};

use agent_framework_core::transcript::{Entry, Origin};
use agent_framework_core::types::{
    Content, ContentKind, McpResult, Message, OtherContent, Phase, Result, Role, get_property,
};
use serde_json::Value;

use super::item::{Item, raw_item};
use super::reasoning::Reasoning;
use super::search::{self, Key, Side};
use super::{Dialect, calls, computer, groups, mcp, parts, shell};

/// One step on the way to the list.
enum Step<'a> {
    Item(Value),
    /// The output of an MCP call. It goes into the item of the call.
    McpOutput(&'a McpResult),
    /// One side of a search. The other side can come later.
    Search(Side<'a>),
}

/// Writes the messages that the model sees.
///
/// `stored`: the service has the conversation. Then it has its own items too, and a second copy is an error there.
pub(super) fn write(entries: &[Entry], stored: bool, dialect: &dyn Dialect) -> Result<Vec<Value>> {
    let seen: Vec<&Entry> = entries.iter().filter(|e| !e.is_excluded()).collect();
    let mut reasoning = Reasoning::none();
    if !stored {
        let contents = seen.iter().flat_map(|entry| &entry.message.contents);
        reasoning = Reasoning::collect(contents, dialect);
        groups::check(&seen, &reasoning, &groups::replayable_searches(&seen))?;
    }
    let mut steps = Vec::new();
    for entry in seen {
        let mut writer = MessageWriter {
            message: &entry.message,
            is_loaded: is_loaded(entry),
            stored,
            parts: Vec::new(),
            steps: &mut steps,
            is_rich: dialect.takes_rich_output(),
        };
        for content in &entry.message.contents {
            writer.add(content, &mut reasoning)?;
        }
        if entry.marks.cache_point {
            parts::end_cached_part(writer.parts.last_mut());
        }
        writer.close();
    }
    join(steps)
}

/// True for a message of an earlier conversation.
fn is_loaded(entry: &Entry) -> bool {
    let properties = &entry.message.additional_properties;
    matches!(entry.origin, Origin::History(_) | Origin::Context(_))
        || properties.contains_key("_attribution")
}

struct MessageWriter<'a, 'b> {
    message: &'a Message,
    is_loaded: bool,
    stored: bool,
    parts: Vec<Value>,
    steps: &'b mut Vec<Step<'a>>,
    /// The output of a function can have images and files.
    is_rich: bool,
}

impl<'a> MessageWriter<'a, '_> {
    /// Writes the parts so far as one message.
    fn close(&mut self) {
        if !self.parts.is_empty() {
            let role = &self.message.role;
            // The model works better when it sees again which of its texts were the answer.
            let phase = self.message.phase().filter(|_| *role == Role::ASSISTANT);
            let item = Item::new("message")
                .with("role", role.as_str())
                .with("content", std::mem::take(&mut self.parts))
                .maybe("phase", phase.as_ref().map(Phase::as_str));
            self.item(item.into());
        }
    }

    fn item(&mut self, item: Value) {
        self.steps.push(Step::Item(item));
    }

    /// Writes an item that keeps its place between the parts of the message. Other items go before the parts.
    fn item_in_order(&mut self, item: Value) {
        self.close();
        self.item(item);
    }

    fn add(&mut self, content: &'a Content, reasoning: &mut Reasoning<'a>) -> Result<()> {
        match &content.kind {
            // These say something new to the service, also when it keeps the conversation.
            ContentKind::FunctionResult(result) => {
                if let Some(item) = calls::found_tools(content, result) {
                    // This one comes from the service.
                    if !self.stored {
                        self.item(item);
                    }
                } else {
                    self.item(calls::result(content, result, self.is_rich)?);
                }
            }
            ContentKind::ComputerResult(result) => self.item_in_order(computer::result(result)?),
            ContentKind::ApprovalResponse(answer) => {
                if let Some(item) = mcp::response(answer) {
                    self.item(item);
                }
            }
            ContentKind::ShellResult(result) => {
                let key = "agent_framework.local_tool_result";
                let is_local = content.additional_properties.get(key) == Some(&true.into());
                if is_local || !self.stored {
                    self.item_in_order(shell::result(content, result)?);
                }
            }
            // These come from the service.
            ContentKind::Reasoning(_)
            | ContentKind::FunctionCall(_)
            | ContentKind::ShellCall(_)
            | ContentKind::ComputerCall(_)
            | ContentKind::SearchCall(_)
            | ContentKind::SearchResult(_)
            | ContentKind::ApprovalRequest(_)
            | ContentKind::McpCall(_)
            | ContentKind::McpResult(_)
            | ContentKind::Other(_) => {
                if !self.stored {
                    self.add_service_item(content, reasoning)?;
                }
            }
            _ => self.parts.extend(parts::part(&self.message.role, content)?),
        }
        Ok(())
    }

    fn add_service_item(
        &mut self,
        content: &'a Content,
        reasoning: &mut Reasoning<'a>,
    ) -> Result<()> {
        let item = match &content.kind {
            ContentKind::Reasoning(body) => body.id.as_deref().and_then(|id| reasoning.take(id)),
            ContentKind::FunctionCall(call) => {
                if shell::replayed_call(content).is_some() {
                    self.close();
                }
                calls::call(content, call, self.is_loaded)?
            }
            ContentKind::ApprovalRequest(request) => mcp::request(request),
            ContentKind::McpCall(call) => mcp::call(content, call),
            ContentKind::Other(other) => unknown_item(content, other),
            ContentKind::McpResult(result) => {
                self.steps.push(Step::McpOutput(result));
                None
            }
            ContentKind::ShellCall(call) => {
                let id = call.call_id.as_deref();
                self.item_in_order(shell::replay(content, id, "shell_call")?);
                None
            }
            ContentKind::ComputerCall(call) => {
                self.item_in_order(computer::call(content, call)?);
                None
            }
            _ => {
                if let Some(side) = Side::of(content) {
                    self.close();
                    self.steps.push(Step::Search(side));
                }
                None
            }
        };
        if let Some(item) = item {
            self.item(item);
        }
        Ok(())
    }
}

/// An item of the service that the framework does not know goes back as it came.
fn unknown_item(content: &Content, other: &OtherContent) -> Option<Value> {
    let saved = get_property(&content.additional_properties, "openai", "item");
    let item = raw_item(content).or_else(|| saved?.as_object()).cloned();
    if item.is_none() {
        tracing::debug!(
            content = other.type_name,
            "the service has no form for this content"
        );
    }
    item.map(Value::Object)
}

/// Puts outputs into their calls and joins the two sides of each search.
fn join(steps: Vec<Step<'_>>) -> Result<Vec<Value>> {
    let mut out: Vec<Option<Value>> = Vec::with_capacity(steps.len());
    let mut mcp_calls: HashMap<String, usize> = HashMap::new();
    let mut searches: HashMap<Key<'_>, Option<(usize, Side<'_>)>> = HashMap::new();
    for step in steps {
        match step {
            Step::Item(item) => {
                if item.get("type").and_then(Value::as_str) == Some("mcp_call")
                    && let Some(id) = item.get("id").and_then(Value::as_str)
                {
                    mcp_calls.insert(id.to_owned(), out.len());
                }
                out.push(Some(item));
            }
            Step::McpOutput(result) => {
                let place = mcp_calls.get(&result.call_id);
                let call = place.and_then(|place| out.get_mut(*place)?.as_mut());
                if let Some(Value::Object(call)) = call {
                    if !call.contains_key("output") {
                        call.insert("output".to_owned(), mcp::output(result).into());
                    }
                } else {
                    let call_id = &result.call_id;
                    tracing::debug!(call_id, "an MCP result without its call is not sent");
                }
            }
            Step::Search(side) => add_search(side, &mut out, &mut searches)?,
        }
    }
    // In the order of the messages, so that the same request gives the same error.
    let mut open: Vec<_> = searches.into_values().flatten().collect();
    open.sort_by_key(|(place, _)| *place);
    for (place, side) in open {
        if let (Some(slot), Side::Call(content, call)) = (out.get_mut(place), side) {
            *slot = search::item(Some((content, call)), None)?;
        }
    }
    Ok(out.into_iter().flatten().collect())
}

/// `searches` has the place of each call that waits for its result, and nothing for a search that is complete.
fn add_search<'a>(
    side: Side<'a>,
    out: &mut Vec<Option<Value>>,
    searches: &mut HashMap<Key<'a>, Option<(usize, Side<'a>)>>,
) -> Result<()> {
    let (tool, id) = side.key();
    if id.is_empty() {
        return Err(search::wrong(
            "Native search replay requires a tool name and call ID.",
        ));
    }
    let again = |what: &str| {
        let text = format!("Native search replay has a duplicate {tool} {what} ID '{id}'.");
        Err(search::wrong(text))
    };
    match (side, searches.entry((tool, id))) {
        (Side::Call(..), Slot::Occupied(_)) => return again("call"),
        (Side::Call(..), Slot::Vacant(slot)) => {
            slot.insert(Some((out.len(), side)));
            out.push(None);
        }
        (Side::Result(content, result), Slot::Vacant(slot)) => {
            slot.insert(None);
            out.push(search::item(None, Some((content, result)))?);
        }
        (Side::Result(content, result), Slot::Occupied(mut slot)) => {
            let Some((place, Side::Call(call_content, call))) = slot.insert(None) else {
                return again("result");
            };
            if let Some(slot) = out.get_mut(place) {
                *slot = search::item(Some((call_content, call)), Some((content, result)))?;
            }
        }
    }
    Ok(())
}
