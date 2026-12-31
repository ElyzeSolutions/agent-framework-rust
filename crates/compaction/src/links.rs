//! Which later message answers which earlier one.
//!
//! A result belongs to the call with its id, also when other messages are between them. When two open calls have the same id, the
//! framework id says which one the result answers. Without it nobody knows, so the result stays alone.

use std::collections::HashMap;

use agent_framework_core::types::{Content, ContentKind, Message, Role};

use crate::questions::Questions;

/// Why two messages stay together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkKind {
    /// A result or an approval request of a call that runs here.
    Local,
    /// A result of a tool that the service ran. An assistant can write it, and it still is a part of the tool group.
    Hosted,
    /// An answer to an approval request.
    Approval,
}

/// A message that answers an earlier one. The two stay together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) earlier: usize,
    pub(crate) later: usize,
    pub(crate) kind: LinkKind,
}

/// All links of a list.
#[derive(Debug, Default)]
pub(crate) struct Links {
    pub(crate) links: Vec<Link>,
    /// For each message the first message that decides about its links. A new annotation must start there or before.
    pub(crate) reach: Vec<usize>,
}

/// The type of the call, the name of a search tool, and the id of the call.
type CallKey<'a> = (&'static str, &'a str, &'a str);

/// What a content does to the open calls.
#[derive(Clone, Copy)]
enum Part<'a> {
    /// With the framework id, when the content has one.
    Call(CallKey<'a>, Option<&'a str>),
    Result(CallKey<'a>, Option<&'a str>),
    Request(&'a Content),
    Response(&'a Content),
}

/// The calls and requests before the current message.
#[derive(Default)]
struct Open<'a> {
    /// Each call with its framework id and its message.
    calls: HashMap<CallKey<'a>, Vec<(Option<&'a str>, usize)>>,
    questions: Questions<'a>,
    /// All messages with a request that waits for a person, for the key of its call.
    requests: HashMap<&'a str, Vec<usize>>,
    /// The calls that only a request has, each with its framework id and its latest request. The result of such a call belongs to the
    /// request.
    asked: HashMap<CallKey<'a>, Vec<(Option<&'a str>, usize)>>,
}

impl Links {
    pub(crate) fn of(messages: &[&Message]) -> Self {
        let mut open = Open::default();
        let mut found = Self::default();
        for (later, message) in messages.iter().enumerate() {
            let mut reach = later;
            for content in &message.contents {
                let Some(part) = part(message, content) else {
                    continue;
                };
                let (first, link) = open.take(part, later);
                reach = first.map_or(reach, |first| reach.min(first));
                if let Some((earlier, mut kind)) = link {
                    if kind == LinkKind::Local
                        && messages.get(earlier).is_some_and(|m| has_search(m))
                    {
                        kind = LinkKind::Hosted;
                    }
                    found.links.push(Link {
                        earlier,
                        later,
                        kind,
                    });
                }
            }
            found.reach.push(reach);
        }
        found
    }
}

impl<'a> Open<'a> {
    /// Removes a call that only a request has, and gives the place of the request. `choose` gets the framework ids of the calls.
    fn take_asked(
        &mut self,
        key: &CallKey<'a>,
        choose: impl Fn(&[Option<&str>]) -> Option<usize>,
    ) -> Option<usize> {
        let asked = self.asked.get_mut(key)?;
        let (_, request) = asked.remove(choose(&ids_of(asked))?);
        if asked.is_empty() {
            self.asked.remove(key);
        }
        Some(request)
    }

    /// Gives the first message that this part can belong to, and the one that it does belong to.
    fn take(&mut self, part: Part<'a>, at: usize) -> (Option<usize>, Option<(usize, LinkKind)>) {
        match part {
            Part::Call(key, id) => {
                self.take_asked(&key, |ids| place_of(ids, id));
                self.calls.entry(key).or_default().push((id, at));
                (None, None)
            }
            Part::Result(key, id) => {
                let Some(open) = self.calls.get_mut(&key) else {
                    let asked = self.take_asked(&key, |ids| answered_by(ids, id));
                    return (asked, asked.map(|request| (request, LinkKind::Local)));
                };
                let first = open.first().map(|(_, call)| *call);
                let only = only_call(open, id).map(|place| open.remove(place).1);
                if open.is_empty() {
                    // The call is finished. A later request with this id asks about a call of its own.
                    self.calls.remove(&key);
                }
                let kind = if is_hosted(key.0) {
                    LinkKind::Hosted
                } else {
                    LinkKind::Local
                };
                (first, only.map(|call| (call, kind)))
            }
            Part::Request(request) => {
                if let Some(key) = self.questions.ask(request, at) {
                    self.requests.entry(key).or_default().push(at);
                }
                // The call stays open: its result comes later.
                let key = called_function(request).map(|id| ("function_call", "", id));
                let open = key.and_then(|key| self.calls.get(&key));
                let id = request
                    .as_approval_request()
                    .and_then(|request| own_id(&request.function_call));
                if open.is_none()
                    && let Some(key) = local_call(request)
                {
                    let asked = self.asked.entry(key).or_default();
                    // The same request can come again. The latest one counts.
                    if let Some(known) = place_of(&ids_of(asked), id) {
                        asked.remove(known);
                    }
                    asked.push((id, at));
                }
                let first = open.and_then(|open| open.first()).map(|(_, call)| *call);
                let only = open.and_then(|open| open.get(only_call(open, id)?));
                let only = only.map(|(_, call)| *call);
                (first, only.map(|call| (call, LinkKind::Local)))
            }
            Part::Response(response) => {
                // An answer counts one time, and for the latest request. Another round with the same id has a new request.
                let key = self.questions.answer(response);
                let requests = key.and_then(|key| self.requests.remove(key));
                let requests = requests.unwrap_or_default();
                let latest = requests.last();
                (
                    requests.first().copied(),
                    latest.map(|request| (*request, LinkKind::Approval)),
                )
            }
        }
    }
}

fn part<'a>(message: &Message, content: &'a Content) -> Option<Part<'a>> {
    if let ContentKind::ApprovalResponse(_) = &content.kind {
        return Some(Part::Response(content));
    }
    let is_model = message.role == Role::ASSISTANT;
    if !is_model && message.role != Role::TOOL {
        return None;
    }
    if let Some(key) = result_key(content) {
        return Some(Part::Result(key, own_id(content)));
    }
    if !is_model {
        return None;
    }
    if let ContentKind::ApprovalRequest(_) = &content.kind {
        return Some(Part::Request(content));
    }
    call_key(content).map(|key| Part::Call(key, own_id(content)))
}

fn call_key(content: &Content) -> Option<CallKey<'_>> {
    let (name, id) = match &content.kind {
        ContentKind::FunctionCall(call) => ("", call.call_id.as_str()),
        ContentKind::ComputerCall(call) => ("", call.call_id.as_str()),
        ContentKind::McpCall(call) => ("", call.call_id.as_str()),
        ContentKind::ShellCall(call) => ("", call.call_id.as_deref()?),
        ContentKind::CodeInterpreterCall(call) => ("", call.call_id.as_deref()?),
        ContentKind::ImageGenerationCall(call) => ("", call.image_id.as_deref()?),
        ContentKind::SearchCall(call) => (call.tool_name.as_str(), call.call_id.as_str()),
        _ => return None,
    };
    complete(call_type(content)?, name, id)
}

fn result_key(content: &Content) -> Option<CallKey<'_>> {
    let (kind, name, id) = match &content.kind {
        ContentKind::FunctionResult(result) => ("function_call", "", result.call_id.as_str()),
        ContentKind::ComputerResult(result) => ("computer_tool_call", "", result.call_id.as_str()),
        ContentKind::McpResult(result) => ("mcp_server_tool_call", "", result.call_id.as_str()),
        ContentKind::ShellResult(result) => ("shell_tool_call", "", result.call_id.as_deref()?),
        ContentKind::CodeInterpreterResult(result) => {
            ("code_interpreter_tool_call", "", result.call_id.as_deref()?)
        }
        ContentKind::ImageGenerationResult(result) => (
            "image_generation_tool_call",
            "",
            result.image_id.as_deref()?,
        ),
        ContentKind::SearchResult(result) => (
            "search_tool_call",
            result.tool_name.as_str(),
            result.call_id.as_str(),
        ),
        _ => return None,
    };
    complete(kind, name, id)
}

/// A key without an id fits nothing. A search needs the name of its tool too.
fn complete<'a>(kind: &'static str, name: &'a str, id: &'a str) -> Option<CallKey<'a>> {
    let is_complete = !id.is_empty() && (kind != "search_tool_call" || !name.is_empty());
    is_complete.then_some((kind, name, id))
}

/// The type name of a content that calls a tool.
pub(crate) fn call_type(content: &Content) -> Option<&'static str> {
    Some(match &content.kind {
        ContentKind::FunctionCall(_) => "function_call",
        ContentKind::ComputerCall(_) => "computer_tool_call",
        ContentKind::McpCall(_) => "mcp_server_tool_call",
        ContentKind::CodeInterpreterCall(_) => "code_interpreter_tool_call",
        ContentKind::ShellCall(_) => "shell_tool_call",
        ContentKind::ImageGenerationCall(_) => "image_generation_tool_call",
        ContentKind::SearchCall(_) => "search_tool_call",
        _ => return None,
    })
}

/// The service runs the tool, so its result can be in a message of the assistant.
fn is_hosted(call_type: &str) -> bool {
    !matches!(call_type, "function_call" | "computer_tool_call")
}

fn has_search(message: &Message) -> bool {
    let is_search = |content: &Content| matches!(content.kind, ContentKind::SearchCall(_));
    message.contents.iter().any(is_search)
}

/// The function that a request asks about, when it runs here.
fn local_call(request: &Content) -> Option<CallKey<'_>> {
    let call = &*request.as_approval_request()?.function_call;
    match &call.kind {
        ContentKind::FunctionCall(function) if !function.hosted && !call.is_informational() => {
            call_key(call)
        }
        _ => None,
    }
}

/// The id of the call that a request asks about.
fn called_function(request: &Content) -> Option<&str> {
    let call = &request.as_approval_request()?.function_call;
    let id = match &call.kind {
        ContentKind::FunctionCall(call) => &call.call_id,
        ContentKind::McpCall(call) => &call.call_id,
        _ => return None,
    };
    (!id.is_empty()).then_some(id)
}

/// The approval pairs of a list: the message with the request, and the one with the answer.
#[must_use]
pub fn approval_pairs(messages: &[Message]) -> Vec<(usize, usize)> {
    let messages: Vec<_> = messages.iter().collect();
    let links = Links::of(&messages).links;
    let answers = links.iter().filter(|link| link.kind == LinkKind::Approval);
    answers.map(|link| (link.earlier, link.later)).collect()
}

/// True for a message of a tool that has only text. It names no call, so it answers the calls before it.
pub(crate) fn is_text_result(message: &Message) -> bool {
    let is_text = |content: &Content| matches!(content.kind, ContentKind::Text(_));
    message.role == Role::TOOL
        && !message.contents.is_empty()
        && message.contents.iter().all(is_text)
}

/// The framework ids of the calls with one key that have no result yet.
type OpenCalls<'a> = HashMap<CallKey<'a>, Vec<Option<&'a str>>>;

/// The place of the call with this framework id. Without an id on one of the sides, each call with the same key can be it.
fn place_of(calls: &[Option<&str>], id: Option<&str>) -> Option<usize> {
    let exact = calls.iter().position(|call| call.is_some() && *call == id);
    exact.or_else(|| calls.iter().position(|call| call.is_none() || id.is_none()))
}

/// The place of the call with this framework id, or of the only one. None when nobody knows which call it is.
fn only_call(calls: &[(Option<&str>, usize)], id: Option<&str>) -> Option<usize> {
    let exact = calls
        .iter()
        .position(|(call, _)| call.is_some() && *call == id);
    exact.or_else(|| (calls.len() == 1).then_some(0))
}

/// The place of the call that a result with this framework id closes. An unknown id still closes one call.
fn answered_by(calls: &[Option<&str>], id: Option<&str>) -> Option<usize> {
    place_of(calls, id).or_else(|| (!calls.is_empty()).then_some(0))
}

fn ids_of<'a>(asked: &[(Option<&'a str>, usize)]) -> Vec<Option<&'a str>> {
    asked.iter().map(|(id, _)| *id).collect()
}

/// Removes the call that a result closes. `false`: no call with this key is open.
fn close<'a>(open: &mut OpenCalls<'a>, key: &CallKey<'a>, id: Option<&str>) -> bool {
    let Some(calls) = open.get_mut(key) else {
        return false;
    };
    let answered = answered_by(calls, id);
    if let Some(answered) = answered {
        calls.remove(answered);
    }
    answered.is_some()
}

/// The framework id of a call or of a result.
fn own_id(content: &Content) -> Option<&str> {
    let id = match &content.kind {
        ContentKind::FunctionCall(call) => call.id.as_deref(),
        ContentKind::FunctionResult(result) => result.id.as_deref(),
        _ => None,
    };
    id.filter(|id| !id.is_empty())
}

/// True when a call that runs here has no result yet, or a person did not answer a request.
///
/// A tool that the service runs is never open: its answer is complete when it arrives.
pub(crate) fn has_open_call<'a>(messages: impl Iterator<Item = &'a Message>) -> bool {
    let mut calls = OpenCalls::new();
    let mut questions = Questions::default();
    // Calls that only a request has.
    let mut asked = OpenCalls::new();
    for (place, message) in messages.enumerate() {
        if is_text_result(message) {
            calls.clear();
            asked.clear();
        }
        for content in &message.contents {
            match &content.kind {
                ContentKind::ApprovalRequest(request) => {
                    questions.ask(content, place);
                    if let Some(key) = local_call(content) {
                        let id = own_id(&request.function_call);
                        let has = |open: &OpenCalls<'_>| {
                            let calls = open.get(&key);
                            calls.is_some_and(|calls| place_of(calls, id).is_some())
                        };
                        if !has(&calls) && !has(&asked) {
                            asked.entry(key).or_default().push(id);
                        }
                    }
                }
                ContentKind::ApprovalResponse(_) => {
                    questions.answer(content);
                }
                ContentKind::FunctionCall(_) | ContentKind::ComputerCall(_)
                    if !content.is_informational() =>
                {
                    if let Some(key) = call_key(content) {
                        let id = own_id(content);
                        if let Some(only) = asked.get_mut(&key)
                            && let Some(place) = place_of(only, id)
                        {
                            only.remove(place);
                        }
                        calls.entry(key).or_default().push(id);
                    }
                }
                _ => {
                    if let Some(key) = result_key(content) {
                        let id = own_id(content);
                        let _ = close(&mut calls, &key, id) || close(&mut asked, &key, id);
                    }
                }
            }
        }
    }
    let is_open = |open: &OpenCalls<'_>| open.values().any(|calls| !calls.is_empty());
    !questions.is_empty() || is_open(&asked) || is_open(&calls)
}
