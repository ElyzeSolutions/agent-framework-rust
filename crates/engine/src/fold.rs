//! Puts the results and the pauses of a batch into the answer.

use std::collections::BTreeMap;

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Content, Message, Role};

use crate::contents::id_of;

/// What a batch gives to the caller and to the next model call.
pub(crate) struct Folded {
    /// The updates for the reader, in the order of the model.
    pub(crate) updates: Vec<ChatResponseUpdate>,
    /// The results, for the case that the next model call fails.
    pub(crate) results: Vec<Content>,
    /// Somebody must answer first.
    pub(crate) is_pause: bool,
}

/// Adds the parts of a batch to the answer that has its calls.
pub(crate) fn fold(response: &mut ChatResponse, groups: Vec<Vec<Content>>) -> Folded {
    let contents: Vec<Content> = groups.into_iter().flatten().collect();
    let is_pause = contents.iter().any(is_waiting);
    let is_result = |content: &&Content| content.as_function_result().is_some();
    let results = contents.iter().filter(is_result).cloned().collect();
    let updates = if is_pause {
        fold_pause(response, contents)
    } else {
        response.messages.push(Message::tool(contents.clone()));
        vec![update(Role::TOOL, contents)]
    };
    Folded {
        updates,
        results,
        is_pause,
    }
}

/// True when the answer has a call for a computer that nobody has made yet.
pub(crate) fn has_waiting_computer_call(response: &ChatResponse) -> bool {
    let mut contents = response
        .messages
        .iter()
        .flat_map(|message| &message.contents);
    contents.any(|content| content.as_computer_call().is_some() && content.user_input_request)
}

pub(crate) fn is_waiting(content: &Content) -> bool {
    content.user_input_request
        || content.as_function_call().is_some()
        || content.as_approval_request().is_some()
}

/// A paused call takes the place of the call of the model. Requests go to the assistant, results to the tool.
fn fold_pause(response: &mut ChatResponse, contents: Vec<Content>) -> Vec<ChatResponseUpdate> {
    let shown = contents.iter().cloned().map(without_arguments).collect();
    let updates = by_role(shown).into_iter();
    let updates = updates
        .map(|(role, contents)| update(role, contents))
        .collect();
    let has_paused_call = contents
        .iter()
        .any(|content| content.as_function_call().is_some());
    let mut requests = Vec::new();
    let mut new = Vec::new();
    for content in contents {
        if let Some(call) = content.as_function_call() {
            requests.push((call.id.clone(), content));
        } else if let Some(request) = content.as_approval_request().filter(|_| has_paused_call) {
            requests.push((id_of(&request.function_call).map(str::to_owned), content));
        } else {
            new.push(content);
        }
    }
    let left = place_requests(response, requests);
    let new = by_role(new.into_iter().chain(left).collect());
    let is_for_assistant = new.iter().all(|(role, _)| *role == Role::ASSISTANT);
    match response.messages.first_mut() {
        Some(first) if is_for_assistant && first.role == Role::ASSISTANT => {
            let new = new.into_iter().flat_map(|(_, contents)| contents);
            first.contents.extend(new);
        }
        _ => {
            let new = new.into_iter();
            let new = new.map(|(role, contents)| Message::new(role, contents));
            response.messages.extend(new);
        }
    }
    updates
}

fn is_call(content: &Content) -> bool {
    content.as_function_call().is_some()
}

/// Puts each paused call in the place of its call, and each approval request behind its call. The rest has no call in the answer.
fn place_requests(
    response: &mut ChatResponse,
    requests: Vec<(Option<String>, Content)>,
) -> Vec<Content> {
    let (mut by_id, mut left) = (BTreeMap::new(), Vec::new());
    for (id, request) in requests {
        match id {
            // One call can have more than one request.
            Some(id) => by_id.entry(id).or_insert_with(Vec::new).push(request),
            None => left.push(request),
        }
    }
    if by_id.is_empty() {
        return left;
    }
    for message in &mut response.messages {
        let has_request =
            |content: &Content| id_of(content).is_some_and(|id| by_id.contains_key(id));
        if !message
            .contents
            .iter()
            .any(|content| content.as_function_call().is_some() && has_request(content))
        {
            continue;
        }
        let mut contents = Vec::with_capacity(message.contents.len() + by_id.len());
        for content in std::mem::take(&mut message.contents) {
            let requests = match content.as_function_call() {
                Some(_) => id_of(&content).and_then(|id| by_id.remove(id)),
                None => None,
            };
            let requests = requests.unwrap_or_default();
            if !requests.iter().any(is_call) {
                contents.push(content);
            }
            contents.extend(requests);
        }
        message.contents = contents;
    }
    let rest = by_id.into_values().flatten();
    left.extend(rest.filter(|content| !is_call(content)));
    left
}

/// The reader has the arguments of a paused call already. A second copy would double them in the joined answer.
fn without_arguments(mut content: Content) -> Content {
    if let Some(call) = content.as_function_call_mut() {
        call.arguments = None;
    }
    content
}

/// Neighbors for the same role share a message.
pub(crate) fn by_role(contents: Vec<Content>) -> Vec<(Role, Vec<Content>)> {
    let mut groups: Vec<(Role, Vec<Content>)> = Vec::new();
    for content in contents {
        let is_request = content.as_function_call().is_some() || content.user_input_request;
        let role = if is_request {
            Role::ASSISTANT
        } else {
            Role::TOOL
        };
        match groups.last_mut() {
            Some((last, group)) if *last == role => group.push(content),
            _ => groups.push((role, vec![content])),
        }
    }
    groups
}

pub(crate) fn update(role: Role, contents: Vec<Content>) -> ChatResponseUpdate {
    ChatResponseUpdate {
        role: Some(role),
        ..ChatResponseUpdate::new(contents)
    }
}
