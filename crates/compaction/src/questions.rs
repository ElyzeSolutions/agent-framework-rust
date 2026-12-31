//! Which requests for an approval still wait for a person.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{Content, ContentKind, Message, Role};

/// A request that nobody has answered.
struct Asked<'a> {
    /// The message with the request.
    place: usize,
    /// The framework id of its call.
    call: Option<&'a str>,
}

/// The open requests of a list.
///
/// A provider can give two calls the same `call_id`. So the framework id of a call decides, and the `call_id` only counts without it.
#[derive(Default)]
pub(crate) struct Questions<'a> {
    open: HashMap<&'a str, Asked<'a>>,
    /// The key of the call for each id of a request. An answer can have only this id.
    by_request: HashMap<&'a str, &'a str>,
    /// The key of the latest call with a request for each `call_id`.
    by_call_id: HashMap<&'a str, &'a str>,
}

impl<'a> Questions<'a> {
    pub(crate) fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// Takes a request, and gives the key of its call. The same request can come again, and then the first place stays.
    pub(crate) fn ask(&mut self, request: &'a Content, place: usize) -> Option<&'a str> {
        let ids = Ids::of(request);
        let key = ids.key()?;
        self.by_request.extend(ids.request.map(|id| (id, key)));
        self.by_call_id.extend(ids.call_id.map(|id| (id, key)));
        let call = ids.call;
        self.open.entry(key).or_insert(Asked { place, call });
        Some(key)
    }

    /// Takes the answer of a person, and gives the key of the call that it closes.
    pub(crate) fn answer(&mut self, response: &'a Content) -> Option<&'a str> {
        let ids = Ids::of(response);
        let is_open = |key: &&str| self.open.contains_key(*key);
        let own = ids.call.filter(is_open);
        let named = || ids.request.and_then(|id| self.by_request.get(id).copied());
        let key = own.or_else(named).or_else(|| {
            let latest = self.by_call_id.get(ids.call_id.or(ids.request)?)?;
            let asked = self.open.get(latest)?;
            // The framework ids say that this is another call.
            let is_other = asked.call.is_some() && ids.call.is_some();
            (!is_other).then_some(*latest)
        });
        let key = key.or_else(|| ids.request.filter(is_open))?;
        self.open.remove(key).map(|_| key)
    }
}

/// What a request or an answer says about its call. None of the ids is empty.
struct Ids<'a> {
    request: Option<&'a str>,
    /// The framework id of the call.
    call: Option<&'a str>,
    /// The id that the provider gave the call.
    call_id: Option<&'a str>,
}

impl<'a> Ids<'a> {
    fn of(content: &'a Content) -> Self {
        let (request, call) = match &content.kind {
            ContentKind::ApprovalRequest(request) => {
                (Some(&request.id), Some(&request.function_call))
            }
            ContentKind::ApprovalResponse(response) => {
                (Some(&response.id), response.function_call.as_ref())
            }
            _ => (None, None),
        };
        let (call, call_id) = match call.map(|call| &call.kind) {
            Some(ContentKind::FunctionCall(call)) => (call.id.as_ref(), Some(&call.call_id)),
            Some(ContentKind::ComputerCall(call)) => (Some(&call.id), Some(&call.call_id)),
            Some(ContentKind::McpCall(call)) => (None, Some(&call.call_id)),
            Some(ContentKind::ShellCall(call)) => (None, call.call_id.as_ref()),
            _ => (None, None),
        };
        let filled = |id: Option<&'a String>| id.map(String::as_str).filter(|id| !id.is_empty());
        Self {
            request: filled(request),
            call: filled(call),
            call_id: filled(call_id),
        }
    }

    fn key(&self) -> Option<&'a str> {
        self.call.or(self.call_id).or(self.request)
    }
}

/// The messages with a request for an approval that nobody has answered, in order. A message with two such requests is there one time.
///
/// A store that removes old messages keeps them, because the answer of the person needs the request.
#[must_use]
pub fn open_approvals(messages: &[Message]) -> Vec<usize> {
    let mut questions = Questions::default();
    let mut answered = HashSet::new();
    for (place, message) in messages.iter().enumerate() {
        for content in &message.contents {
            match &content.kind {
                ContentKind::ApprovalResponse(_) => answered.extend(questions.answer(content)),
                // The same request can be there again, for example after a second run.
                ContentKind::ApprovalRequest(_)
                    if message.role == Role::ASSISTANT
                        && Ids::of(content)
                            .key()
                            .is_some_and(|key| !answered.contains(key)) =>
                {
                    questions.ask(content, place);
                }
                _ => {}
            }
        }
    }
    let mut places: Vec<_> = questions.open.values().map(|asked| asked.place).collect();
    places.sort_unstable();
    places.dedup();
    places
}
