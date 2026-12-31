//! Which later message answers which earlier one.
//!
//! A result belongs to the call with its id, also when other messages are between them. When two open calls have the same id, nobody
//! knows which one the result answers, so it stays alone.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{Content, ContentKind, Message, Role};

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
    Call(CallKey<'a>),
    Result(CallKey<'a>),
    Request(&'a Content),
    Response(&'a Content),
}

/// The calls and requests before the current message.
#[derive(Default)]
struct Open<'a> {
    calls: HashMap<CallKey<'a>, Vec<usize>>,
    /// The requests that wait for a person, for each identity.
    requests: HashMap<&'a str, Vec<usize>>,
    /// The identity of the request with this id. An answer can have only the id.
    identities: HashMap<&'a str, &'a str>,
    /// The latest request for each call that no other content has. The result of such a call belongs to the request.
    asked: HashMap<CallKey<'a>, usize>,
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
    /// Gives the first message that this part can belong to, and the one that it does belong to.
    fn take(&mut self, part: Part<'a>, at: usize) -> (Option<usize>, Option<(usize, LinkKind)>) {
        match part {
            Part::Call(key) => {
                self.asked.remove(&key);
                self.calls.entry(key).or_default().push(at);
                (None, None)
            }
            Part::Result(key) => {
                let Some(open) = self.calls.get_mut(&key) else {
                    let asked = self.asked.remove(&key);
                    return (asked, asked.map(|request| (request, LinkKind::Local)));
                };
                let first = open.first().copied();
                let only = first.filter(|_| open.len() == 1);
                if only.is_some() {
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
                if let Some(identity) = approval_identity(request) {
                    self.requests.entry(identity).or_default().push(at);
                    self.identities
                        .extend(approval_id(request).map(|id| (id, identity)));
                }
                // The call stays open: its result comes later.
                let key = called_function(request).map(|id| ("function_call", "", id));
                let open = key.and_then(|key| self.calls.get(&key));
                if open.is_none() {
                    self.asked.extend(local_call(request).map(|key| (key, at)));
                }
                let first = open.and_then(|open| open.first().copied());
                let only = first.filter(|_| open.is_some_and(|open| open.len() == 1));
                (first, only.map(|call| (call, LinkKind::Local)))
            }
            Part::Response(response) => {
                // An answer counts one time, and for the latest request. Another round with the same id has a new request.
                let requests = approval_identity(response)
                    .and_then(|identity| self.requests.remove(identity))
                    .or_else(|| {
                        let identity = self.identities.get(approval_id(response)?)?;
                        self.requests.remove(identity)
                    })
                    .unwrap_or_default();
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
        return Some(Part::Result(key));
    }
    if !is_model {
        return None;
    }
    if let ContentKind::ApprovalRequest(_) = &content.kind {
        return Some(Part::Request(content));
    }
    call_key(content).map(Part::Call)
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

/// The id that a request and its answer share: the one of the call, else the one of the item, else the one of the request.
fn approval_identity(content: &Content) -> Option<&str> {
    let (id, call) = match &content.kind {
        ContentKind::ApprovalRequest(request) => (&request.id, Some(&request.function_call)),
        ContentKind::ApprovalResponse(response) => (&response.id, response.function_call.as_ref()),
        _ => return None,
    };
    let call = call.map(|call| &call.kind);
    let (call_id, item_id) = match call {
        Some(ContentKind::FunctionCall(call)) => (Some(&call.call_id), call.id.as_ref()),
        Some(ContentKind::ComputerCall(call)) => (Some(&call.call_id), Some(&call.id)),
        Some(ContentKind::McpCall(call)) => (Some(&call.call_id), None),
        Some(ContentKind::ShellCall(call)) => (call.call_id.as_ref(), None),
        _ => (None, None),
    };
    [call_id, item_id, Some(id)]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .find(|identity| !identity.is_empty())
}

/// The own id of a request or of an answer.
fn approval_id(content: &Content) -> Option<&str> {
    let id = match &content.kind {
        ContentKind::ApprovalRequest(request) => &request.id,
        ContentKind::ApprovalResponse(response) => &response.id,
        _ => return None,
    };
    (!id.is_empty()).then_some(id)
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

/// The messages with a request for an approval that nobody has answered, in order. A message with two such requests is there one time.
///
/// A store that removes old messages keeps them, because the answer of the person needs the request.
#[must_use]
pub fn open_approvals(messages: &[Message]) -> Vec<usize> {
    let mut open: HashMap<&str, usize> = HashMap::new();
    let mut answered = HashSet::new();
    for (place, message) in messages.iter().enumerate() {
        for content in &message.contents {
            let Some(identity) = approval_identity(content) else {
                continue;
            };
            if matches!(content.kind, ContentKind::ApprovalResponse(_)) {
                if open.remove(identity).is_some() {
                    answered.insert(identity);
                }
            } else if message.role == Role::ASSISTANT && !answered.contains(identity) {
                // The same request can be there again, for example after a second run.
                open.entry(identity).or_insert(place);
            }
        }
    }
    let mut places: Vec<_> = open.into_values().collect();
    places.sort_unstable();
    places.dedup();
    places
}

/// True for a message of a tool that has only text. It names no call, so it answers the calls before it.
pub(crate) fn is_text_result(message: &Message) -> bool {
    let is_text = |content: &Content| matches!(content.kind, ContentKind::Text(_));
    message.role == Role::TOOL
        && !message.contents.is_empty()
        && message.contents.iter().all(is_text)
}

/// True when a call that runs here has no result yet, or a person did not answer a request.
///
/// A tool that the service runs is never open: its answer is complete when it arrives.
pub(crate) fn has_open_call<'a>(messages: impl Iterator<Item = &'a Message>) -> bool {
    let mut calls: HashMap<CallKey<'_>, usize> = HashMap::new();
    let mut requests = HashSet::new();
    let mut identities = HashMap::new();
    // Calls that only a request has.
    let mut asked = HashSet::new();
    for message in messages {
        if is_text_result(message) {
            calls.clear();
            asked.clear();
        }
        for content in &message.contents {
            match &content.kind {
                ContentKind::ApprovalRequest(_) => {
                    let identity = approval_identity(content);
                    requests.extend(identity);
                    identities.extend(approval_id(content).zip(identity));
                    if let Some(key) = local_call(content).filter(|key| !calls.contains_key(key)) {
                        asked.insert(key);
                    }
                }
                ContentKind::ApprovalResponse(_) => {
                    let known = approval_identity(content).filter(|id| requests.contains(id));
                    let named = || identities.get(approval_id(content)?).copied();
                    if let Some(identity) = known.or_else(named) {
                        requests.remove(identity);
                    }
                }
                ContentKind::FunctionCall(_) | ContentKind::ComputerCall(_)
                    if !content.is_informational() =>
                {
                    if let Some(key) = call_key(content) {
                        asked.remove(&key);
                        *calls.entry(key).or_default() += 1;
                    }
                }
                _ => {
                    let Some(key) = result_key(content) else {
                        continue;
                    };
                    if let Some(open) = calls.get_mut(&key) {
                        *open -= 1;
                        if *open == 0 {
                            calls.remove(&key);
                        }
                    } else {
                        asked.remove(&key);
                    }
                }
            }
        }
    }
    !requests.is_empty() || !asked.is_empty() || !calls.is_empty()
}
