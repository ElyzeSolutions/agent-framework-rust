//! Finds the function call that a chunk of a stream belongs to.

use std::collections::HashMap;

use crate::Result;
use crate::content::{Content, FunctionCall};

/// The places of the function calls in one message, by the `call_id` of the provider.
///
/// Calls of a stream can come in turns. Without this index, each chunk would search the whole message.
#[derive(Debug, Clone, Default)]
pub(super) struct Calls(HashMap<String, Places>);

#[derive(Debug, Clone, Default)]
struct Places {
    last: usize,
    /// Calls that had no framework id when they came, the last one at the end.
    without_id: Vec<usize>,
}

impl Calls {
    /// The calls of a message that exists already.
    pub(super) fn of(contents: &[Content]) -> Self {
        let mut calls = Self::default();
        for (place, content) in contents.iter().enumerate() {
            if let Some(call) = content.as_function_call() {
                calls.add(place, call);
            }
        }
        calls
    }

    /// Forgets all calls.
    pub(super) fn clear(&mut self) {
        // A map keeps its memory when it is cleared, and each later message would go through all of it again.
        self.0 = HashMap::new();
    }

    /// Adds a chunk to its call, or puts it at the end as a new call.
    pub(super) fn join(&mut self, contents: &mut Vec<Content>, chunk: Content) -> Result<()> {
        let place = chunk.as_function_call().and_then(|call| {
            if call.call_id.is_empty() {
                contents.len().checked_sub(1)
            } else {
                self.find(contents, call)
            }
        });
        if let Some(place) = place
            && let Some(existing) = contents.get_mut(place)
            && let Some(call) = existing.as_function_call()
        {
            let had_id = call.id.is_some();
            match existing.check_join(&chunk) {
                Ok(()) => {
                    existing.join_same(chunk);
                    // An empty id does not survive a chunk without one. Then the call is open for more of them.
                    let call = existing.as_function_call();
                    if let Some(call) = call.filter(|call| had_id && call.id.is_none()) {
                        self.add(place, call);
                    }
                    return Ok(());
                }
                Err(error) if error.kind().is_content() => {}
                Err(error) => return Err(error),
            }
        }
        if let Some(call) = chunk.as_function_call() {
            self.add(contents.len(), call);
        }
        contents.push(chunk);
        Ok(())
    }

    fn add(&mut self, place: usize, call: &FunctionCall) {
        if call.call_id.is_empty() {
            return;
        }
        let places = self.0.entry(call.call_id.clone()).or_default();
        places.last = place;
        if call.id.is_none() {
            places.without_id.push(place);
        }
    }

    /// The last call with this `call_id`. A provider can use a `call_id` again, so a chunk without a framework id never belongs
    /// to a call that has one.
    fn find(&mut self, contents: &[Content], chunk: &FunctionCall) -> Option<usize> {
        let places = self.0.get_mut(&chunk.call_id)?;
        if chunk.id.is_some() {
            return Some(places.last);
        }
        let has_no_id = |place: &usize| {
            let call = contents.get(*place).and_then(Content::as_function_call);
            call.is_some_and(|call| call.id.is_none())
        };
        while places
            .without_id
            .last()
            .is_some_and(|place| !has_no_id(place))
        {
            places.without_id.pop();
        }
        places.without_id.last().copied()
    }
}
