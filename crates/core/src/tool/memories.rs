//! Reads the memories behind a tool, also when agents are tools of each other.

use std::cell::RefCell;
use std::sync::Arc;

use super::Tool;
use crate::StateId;

thread_local! {
    /// The tools of this walk. The list holds them, so no other tool can get their address.
    static SEEN: RefCell<Vec<Tool>> = const { RefCell::new(Vec::new()) };
}

/// Reads one tool with `read`. A tool that the same walk already met gives nothing: its memories are in the answer once.
pub(super) fn once(tool: &Tool, read: impl FnOnce() -> Vec<StateId>) -> Vec<StateId> {
    let place = SEEN.with_borrow_mut(|seen| {
        let is_new = !seen.iter().any(|one| is_same(one, tool));
        is_new.then(|| {
            seen.push(tool.clone());
            seen.len()
        })
    });
    let Some(place) = place else {
        return Vec::new();
    };
    // Not `then_some`: that one makes an `End` each time, and it would end the walk at once.
    let _end = if place == 1 { Some(End) } else { None };
    read()
}

/// The first tool ends the walk, also after a panic.
struct End;

impl Drop for End {
    fn drop(&mut self) {
        // The tools go after the list is free again.
        drop(SEEN.take());
    }
}

/// An agent can make its tools anew for each question, so two tools of the same agent count as one.
fn is_same(one: &Tool, other: &Tool) -> bool {
    match (one.agent(), other.agent()) {
        (Some(one), Some(other)) => Arc::ptr_eq(one, other),
        _ => one.is_same(other),
    }
}
