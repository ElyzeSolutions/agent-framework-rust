//! Removes questions about approvals that are answered already.

use std::collections::{HashMap, HashSet, VecDeque};

use agent_framework_core::types::{
    ApprovalRequest, ApprovalResponse, Content, ContentKind, Message,
};
use serde_json::Value;

/// The mark on a request that takes the place of an older one, because the call changed after the decision.
const REPLACEMENT: &str = "_replacement_approval_request";

/// Removes requests and decisions about calls that have a result, and messages without contents.
///
/// A loaded history goes through this before the model gets it. Else an old decision looks like a new one. The calls and the results
/// stay. A request without a decision stays, and a decision without a result stays.
///
/// A model can use a `call_id` again. So the first open request gets the first result, and a late decision about a finished call does
/// not touch a later call.
#[must_use]
pub fn remove_finished_approvals(mut messages: Vec<Message>) -> Vec<Message> {
    let mut contents = messages.iter().flat_map(|message| &message.contents);
    if contents.any(is_approval) {
        let open = Ledger::of(&messages).open();
        for (number, message) in messages.iter_mut().enumerate() {
            let mut place = 0..;
            message.contents.retain(|content| {
                let place = (number, place.next().unwrap_or_default());
                !is_approval(content) || open.contains(&place)
            });
        }
    }
    messages.retain(|message| !message.contents.is_empty());
    messages
}

fn is_approval(content: &Content) -> bool {
    matches!(
        content.kind,
        ContentKind::ApprovalRequest(_) | ContentKind::ApprovalResponse(_)
    )
}

/// The number of the message, and the number of the content in it.
type Place = (usize, usize);

/// A request or a decision that waits for the result of its call.
struct Waiting<'a> {
    id: &'a str,
    /// The framework id of the call.
    call: Option<&'a str>,
    /// For a decision: the request that it answers.
    request: Option<Request<'a>>,
}

#[derive(Clone, Copy)]
struct Request<'a> {
    id: &'a str,
    place: Place,
}

/// What is open while the messages go by.
#[derive(Default)]
struct Ledger<'a> {
    open_requests: HashMap<&'a str, Place>,
    open_decisions: HashMap<&'a str, Place>,
    /// All requests with their ids, also the closed ones.
    requests: HashMap<&'a str, Request<'a>>,
    /// The id of the request for each framework id of a call.
    request_of_call: HashMap<&'a str, &'a str>,
    closed_requests: HashSet<Place>,
    /// The order of requests and decisions for each `call_id`.
    requests_in_order: HashMap<&'a str, VecDeque<Waiting<'a>>>,
    decisions_in_order: HashMap<&'a str, VecDeque<Waiting<'a>>>,
}

impl<'a> Ledger<'a> {
    fn of(messages: &'a [Message]) -> Self {
        let mut ledger = Self::default();
        for (number, message) in messages.iter().enumerate() {
            for (index, content) in message.contents.iter().enumerate() {
                let place = (number, index);
                match &content.kind {
                    ContentKind::ApprovalRequest(request) => {
                        ledger.ask(request, place, is_replacement(content));
                    }
                    ContentKind::ApprovalResponse(decision) => ledger.decide(decision, place),
                    _ => {
                        if let Some((call_id, id)) = finished_call(content) {
                            ledger.finish(call_id, id);
                        }
                    }
                }
            }
        }
        ledger
    }

    fn open(self) -> HashSet<Place> {
        let open = self.open_requests.into_values();
        open.chain(self.open_decisions.into_values()).collect()
    }

    fn ask(&mut self, request: &'a ApprovalRequest, place: Place, is_replacement: bool) {
        let id = request.id.as_str();
        let Some(call) = Call::of(&request.function_call) else {
            return;
        };
        // The same request can come two times. The first one stays.
        if !self.open_requests.contains_key(id) {
            self.open_requests.insert(id, place);
            self.requests.insert(id, Request { id, place });
            let waiting = self.requests_in_order.entry(call.call_id).or_default();
            waiting.push_back(Waiting {
                id,
                call: call.id,
                request: None,
            });
            if let Some(call) = call.id {
                self.request_of_call.insert(call, id);
            }
        }
        // A new question takes the right away from the old decision.
        self.open_decisions.remove(id);
        if is_replacement && let Some(call) = call.id {
            self.open_decisions.remove(call);
        }
    }

    fn decide(&mut self, decision: &'a ApprovalResponse, place: Place) {
        let id = decision.id.as_str();
        let request_id = self.request_of_call.get(id).copied().unwrap_or(id);
        let request = self.requests.get(request_id).copied();
        self.open_requests.remove(request_id);
        if request.is_some_and(|request| self.closed_requests.contains(&request.place)) {
            return;
        }
        let call = decision.function_call.as_deref().and_then(Call::of);
        // The provider runs a hosted call, so no result comes here. It has the decision already.
        let Some(call) = call.filter(|call| !call.is_hosted) else {
            return;
        };
        if !self.open_decisions.contains_key(id) {
            self.open_decisions.insert(id, place);
            let waiting = self.decisions_in_order.entry(call.call_id).or_default();
            waiting.push_back(Waiting {
                id,
                call: call.id,
                request,
            });
        }
    }

    /// A result closes the first open decision for the call, else the first open request.
    ///
    /// Two calls can have the same `call_id`. When both sides have a framework id, it says which call this is.
    fn finish(&mut self, call_id: &str, id: Option<&str>) {
        let decisions = self.decisions_in_order.get_mut(call_id);
        for decision in decisions.into_iter().flat_map(|all| until_empty(all, id)) {
            if self.open_decisions.remove(decision.id).is_some() {
                if let Some(request) = decision.request {
                    self.closed_requests.insert(request.place);
                    self.open_requests.remove(request.id);
                }
                return;
            }
        }
        let requests = self.requests_in_order.get_mut(call_id);
        for request in requests.into_iter().flat_map(|all| until_empty(all, id)) {
            if let Some(place) = self.open_requests.remove(request.id) {
                self.closed_requests.insert(place);
                return;
            }
        }
    }
}

/// Takes one item after the other that can be about the call with this framework id: first the ones that name it, then from the front.
/// What nobody asked for stays.
fn until_empty<'a>(
    queue: &mut VecDeque<Waiting<'a>>,
    id: Option<&str>,
) -> impl Iterator<Item = Waiting<'a>> {
    std::iter::from_fn(move || {
        let exact = queue
            .iter()
            .position(|one| one.call.is_some() && one.call == id);
        let place = exact.or_else(|| {
            queue
                .iter()
                .position(|one| one.call.is_none() || id.is_none())
        });
        queue.remove(place?)
    })
}

fn is_replacement(content: &Content) -> bool {
    content.additional_properties.get(REPLACEMENT) == Some(&Value::Bool(true))
}

/// The call that a request or a decision is about.
struct Call<'a> {
    call_id: &'a str,
    /// The id of the framework for this one call.
    id: Option<&'a str>,
    is_hosted: bool,
}

impl<'a> Call<'a> {
    fn of(content: &'a Content) -> Option<Self> {
        match &content.kind {
            ContentKind::FunctionCall(call) => Some(Self {
                call_id: &call.call_id,
                id: call.id.as_deref(),
                is_hosted: call.hosted,
            }),
            ContentKind::McpCall(call) => Some(Self {
                call_id: &call.call_id,
                id: None,
                is_hosted: true,
            }),
            _ => None,
        }
    }
}

/// The `call_id` and the framework id of a call that needs no decision any more: it has a result, or it asks a person something else now.
fn finished_call(content: &Content) -> Option<(&str, Option<&str>)> {
    let call_id: Option<&str> = match &content.kind {
        ContentKind::FunctionResult(result) => {
            return Some((&result.call_id, result.id.as_deref()));
        }
        _ if !content.user_input_request => None,
        // The framework id of a question can be one of the tool itself.
        ContentKind::FunctionCall(call) => Some(&call.call_id),
        ContentKind::ComputerCall(call) => Some(&call.call_id),
        ContentKind::McpCall(call) => Some(&call.call_id),
        ContentKind::SearchCall(call) => Some(&call.call_id),
        ContentKind::CodeInterpreterCall(call) => call.call_id.as_deref(),
        ContentKind::ShellCall(call) => call.call_id.as_deref(),
        _ => None,
    };
    call_id.map(|call_id| (call_id, None))
}
