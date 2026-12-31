//! Forms groups: messages that must stay together.

use agent_framework_core::transcript::GroupKind;
use agent_framework_core::types::{Content, ContentKind, Message, Role};

use crate::links::{LinkKind, Links, call_type};

/// Messages side by side that belong to one group. A group can have several spans.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Span {
    /// The id of the group.
    pub group_id: String,
    /// What the span is.
    pub kind: GroupKind,
    /// The first message.
    pub first: usize,
    /// The last message.
    pub last: usize,
    /// The group has reasoning.
    pub has_reasoning: bool,
}

/// A span, and the place of the first span of its group.
#[derive(Debug)]
pub(crate) struct Piece {
    pub(crate) kind: GroupKind,
    pub(crate) first: usize,
    /// The place after the last message.
    pub(crate) end: usize,
    pub(crate) has_reasoning: bool,
    pub(crate) root: usize,
}

/// Forms the groups of messages that all have an id, for a program that has no [`MessageList`](agent_framework_core::transcript::MessageList).
///
/// A message without an id gets a group id from its place.
#[must_use]
pub fn group_messages(messages: &[Message]) -> Vec<Span> {
    let messages: Vec<_> = messages.iter().collect();
    let pieces = pieces(&messages, &Links::of(&messages), 0);
    let ids: Vec<_> = pieces
        .iter()
        .map(|piece| group_id(messages.get(piece.first).copied(), piece.first))
        .collect();
    let span = |piece: Piece| Span {
        group_id: ids.get(piece.root).cloned().unwrap_or_default(),
        kind: piece.kind,
        first: piece.first,
        last: piece.end.saturating_sub(1),
        has_reasoning: piece.has_reasoning,
    };
    pieces.into_iter().map(span).collect()
}

/// The id of the group that starts with this message.
pub(crate) fn group_id(first: Option<&Message>, place: usize) -> String {
    match first.and_then(|message| message.message_id.as_deref()) {
        Some(id) if !id.is_empty() => format!("group_{id}"),
        _ => format!("group_index_{place}"),
    }
}

/// Forms the groups from the message at `start` to the end. The links are the ones of the whole list.
pub(crate) fn pieces(messages: &[&Message], links: &Links, start: usize) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut first = start;
    // Up to here the reasoning belongs to no call. So a long run of it is read one time.
    let mut lone_until = start;
    while let Some(message) = messages.get(first) {
        let (kind, end) = extent(messages, first, message, &mut lone_until);
        let members = messages.get(first..end).unwrap_or_default();
        pieces.push(Piece {
            kind,
            first,
            end,
            // Results without their call side by side have no reasoning of their own.
            has_reasoning: message.role != Role::TOOL && members.iter().any(|m| has_reasoning(m)),
            root: pieces.len(),
        });
        first = end;
    }
    link(&mut pieces, links, start);
    pieces
}

/// What the group is that starts here, and the place after its last message.
fn extent(
    messages: &[&Message],
    first: usize,
    message: &Message,
    lone_until: &mut usize,
) -> (GroupKind, usize) {
    if message.role == Role::SYSTEM {
        return (GroupKind::System, first + 1);
    }
    if message.role == Role::USER {
        return (GroupKind::User, first + 1);
    }
    if message.role == Role::TOOL {
        return (GroupKind::ToolCall, skip(messages, first, is_tool));
    }
    if first < *lone_until {
        return (GroupKind::AssistantText, first + 1);
    }
    // Reasoning before a call belongs to the call.
    let call = skip(messages, first, is_only_reasoning);
    if messages.get(call).is_some_and(|message| has_call(message)) {
        let results = skip(messages, call + 1, is_only_reasoning);
        // Reasoning between two calls belongs to the second one. A service refuses a call without its reasoning.
        let is_of_next = messages
            .get(results)
            .is_some_and(|message| has_call(message));
        let end = if is_of_next {
            call + 1
        } else {
            skip(messages, results, is_tool)
        };
        return (GroupKind::ToolCall, end);
    }
    *lone_until = call;
    (GroupKind::AssistantText, first + 1)
}

/// The first place from `from` on where the rule does not hold.
fn skip(messages: &[&Message], from: usize, holds: impl Fn(&Message) -> bool) -> usize {
    let rest = messages.get(from..).unwrap_or_default();
    from + rest.iter().take_while(|message| holds(message)).count()
}

/// Joins the spans that a link connects. The group is the one of the first span.
fn link(pieces: &mut [Piece], links: &Links, start: usize) {
    let mut roots: Vec<usize> = (0..pieces.len()).collect();
    for link in &links.links {
        if link.earlier < start {
            continue;
        }
        let (earlier, later) = (piece_of(pieces, link.earlier), piece_of(pieces, link.later));
        if earlier >= later {
            continue;
        }
        let (one, other) = (find(&mut roots, earlier), find(&mut roots, later));
        if one == other {
            continue;
        }
        if let Some(root) = roots.get_mut(one.max(other)) {
            *root = one.min(other);
        }
        if link.kind == LinkKind::Hosted {
            let kind = pieces.get(earlier).map(|piece| piece.kind);
            if let (Some(kind), Some(piece)) = (kind, pieces.get_mut(later)) {
                piece.kind = kind;
            }
        }
    }
    let mut has_reasoning = vec![false; pieces.len()];
    for (place, piece) in pieces.iter_mut().enumerate() {
        piece.root = find(&mut roots, place);
        if let Some(known) = has_reasoning.get_mut(piece.root) {
            *known |= piece.has_reasoning;
        }
    }
    for piece in pieces {
        piece.has_reasoning = has_reasoning.get(piece.root).copied().unwrap_or_default();
    }
}

/// The place of the span that holds a message.
fn piece_of(pieces: &[Piece], message: usize) -> usize {
    pieces.partition_point(|piece| piece.end <= message)
}

fn find(roots: &mut [usize], mut place: usize) -> usize {
    while let Some(next) = roots.get(place).copied().filter(|next| *next != place) {
        let after = roots.get(next).copied().unwrap_or(next);
        if let Some(root) = roots.get_mut(place) {
            *root = after;
        }
        place = after;
    }
    place
}

fn is_reasoning(content: &Content) -> bool {
    matches!(content.kind, ContentKind::Reasoning(_))
}

fn has_reasoning(message: &Message) -> bool {
    message.contents.iter().any(is_reasoning)
}

pub(crate) fn is_only_reasoning(message: &Message) -> bool {
    message.role == Role::ASSISTANT
        && !message.contents.is_empty()
        && message.contents.iter().all(is_reasoning)
}

fn has_call(message: &Message) -> bool {
    message.role == Role::ASSISTANT
        && message
            .contents
            .iter()
            .any(|content| call_type(content).is_some())
}

fn is_tool(message: &Message) -> bool {
    message.role == Role::TOOL
}
