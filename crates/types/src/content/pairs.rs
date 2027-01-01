use std::collections::{HashMap, HashSet, VecDeque};

use super::{FunctionCall, FunctionResult};

/// The calls of a conversation that wait for their result, each with a value of the caller.
///
/// A provider can use a `call_id` again, also in the same answer. So a result belongs to the call with its framework id, else to the
/// oldest open call with its `call_id`.
///
/// ```
/// use agent_framework_types::{Content, OpenCalls};
///
/// let mut open = OpenCalls::default();
/// for name in ["weather", "stock"] {
///     let call = Content::function_call("p", name, "{}");
///     open.open(call.as_function_call().unwrap(), name);
/// }
/// let result = Content::function_result("p", "Sunny");
/// let (_, name) = open.close(result.as_function_result().unwrap()).unwrap();
/// assert_eq!(name, "weather");
/// ```
#[derive(Debug, Clone)]
pub struct OpenCalls<T> {
    calls: HashMap<String, VecDeque<OpenCall<T>>>,
    /// The ids that [`OpenCalls::open`] gave to the calls that are still open.
    taken: HashSet<String>,
}

#[derive(Debug, Clone)]
struct OpenCall<T> {
    own_id: Option<String>,
    unique_id: String,
    value: T,
}

impl<T> Default for OpenCalls<T> {
    fn default() -> Self {
        Self {
            calls: HashMap::new(),
            taken: HashSet::new(),
        }
    }
}

impl<T> OpenCalls<T> {
    /// Adds a call, and gives an id that no other open call has: its own `call_id`, or this one with a number.
    ///
    /// The id depends only on the calls and results before, so a later request of the same conversation has it again.
    pub fn open(&mut self, call: &FunctionCall, value: T) -> String {
        let first = call.call_id.clone();
        let others = (2_u64..).map(|number| format!("{first}-{number}"));
        let mut ids = std::iter::once(first.clone()).chain(others);
        let unique_id = ids
            .find(|id| !self.taken.contains(id))
            .unwrap_or_else(|| first.clone());
        self.taken.insert(unique_id.clone());
        self.calls.entry(first).or_default().push_back(OpenCall {
            own_id: call.id.clone(),
            unique_id: unique_id.clone(),
            value,
        });
        unique_id
    }

    /// Takes the call that this result answers: the id that [`OpenCalls::open`] gave, and the value. `None` without an open call.
    pub fn close(&mut self, result: &FunctionResult) -> Option<(String, T)> {
        let calls = self.calls.get_mut(&result.call_id)?;
        let is_own = |call: &OpenCall<T>| call.own_id.is_some() && call.own_id == result.id;
        let place = calls.iter().position(is_own).unwrap_or_default();
        let call = calls.remove(place)?;
        self.taken.remove(&call.unique_id);
        Some((call.unique_id, call.value))
    }

    /// The values of the calls that are still open, in no order.
    pub fn into_values(self) -> impl Iterator<Item = T> {
        self.calls.into_values().flatten().map(|call| call.value)
    }
}
