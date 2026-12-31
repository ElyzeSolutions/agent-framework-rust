//! Finds out what a hook did with a list of messages.

use std::collections::{HashMap, VecDeque};

use agent_framework_core::types::{Content, Error, Message, Raw, Role};
use serde_json::Value;

use super::{contents_from_wire, role_from_wire, unusable};

/// One message of the new list.
pub(super) enum Step {
    /// The old message at this place, as it is.
    Keep(usize),
    /// The old message at this place with other contents.
    Change(usize, Vec<Content>),
    /// A message that was not there.
    Add(Message),
}

/// True for a list of messages, and not for a list of contents.
pub(super) fn are_messages(value: &Value) -> bool {
    value.as_array().is_some_and(|items| {
        !items.is_empty() && items.iter().all(|item| item.get("content").is_some())
    })
}

/// Compares the list of a hook with the one that it got. The new list counts: what is not in it is gone.
///
/// Messages are found by what they say, not by their place. So a message that a hook removes or adds in the middle does not move the
/// text of one message into another one. A message with another text is the old one only when that one is not further down the list
/// and has the same role. Each message is looked at a fixed number of times, so a long conversation costs no more than its length.
pub(super) fn steps(before: &[Value], after: &Value, point: &str) -> Result<Vec<Step>, Error> {
    let Value::Array(after) = after else {
        return Err(unusable(format!(
            "agent-hooks {point} transform must produce a list of messages."
        )));
    };
    let mut places: HashMap<&Value, VecDeque<usize>> = HashMap::new();
    for (place, message) in before.iter().enumerate() {
        places.entry(message).or_default().push_back(place);
    }
    // How often each message is still to come.
    let mut later: HashMap<&Value, usize> = HashMap::new();
    for item in after {
        *later.entry(item).or_default() += 1;
    }
    let mut next = 0;
    let mut steps = Vec::with_capacity(after.len());
    for item in after {
        let content = item
            .as_object()
            .and_then(|item| Some((item, item.get("content")?)));
        let Some((fields, content)) = content else {
            return Err(unusable(format!(
                "agent-hooks {point} transform produced a message without role/content."
            )));
        };
        if let Some(count) = later.get_mut(item) {
            *count -= 1;
        }
        if let Some(same) = places.get_mut(item) {
            while same.front().is_some_and(|place| *place < next) {
                same.pop_front();
            }
            if let Some(place) = same.pop_front() {
                steps.push(Step::Keep(place));
                next = place + 1;
                continue;
            }
        }
        let role = role_from_wire(fields, Role::USER.as_str(), point)?;
        let contents = contents_from_wire(content, point)?;
        let is_changed = before.get(next).is_some_and(|old| {
            let comes_later = later.get(old).is_some_and(|count| *count > 0);
            let old_role = old.get("role").and_then(Value::as_str);
            !comes_later && old_role == Some(role.as_str())
        });
        if is_changed {
            steps.push(Step::Change(next, contents));
            next += 1;
        } else {
            steps.push(Step::Add(Message::new(role, contents)));
        }
    }
    Ok(steps)
}

/// Gives a message other contents. What the provider said about the old ones goes with them.
pub(super) fn change(message: &mut Message, contents: Vec<Content>) {
    message.contents = contents;
    message.raw = Raw::default();
}

/// Makes the new list.
pub(super) fn follow(messages: &mut Vec<Message>, steps: Vec<Step>) {
    let mut old: Vec<Option<Message>> = std::mem::take(messages).into_iter().map(Some).collect();
    let mut take = |place: usize| old.get_mut(place).and_then(Option::take);
    let made = steps.into_iter().filter_map(|step| match step {
        Step::Keep(place) => take(place),
        Step::Change(place, contents) => take(place).map(|mut message| {
            change(&mut message, contents);
            message
        }),
        Step::Add(message) => Some(message),
    });
    messages.extend(made);
}
