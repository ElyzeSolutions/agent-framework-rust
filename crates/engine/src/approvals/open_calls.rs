//! The calls without a result, sorted by what they wait for.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::correlate::{Kind, Occurrence};

/// The newest calls first, then the calls of the host, then the calls that may have run. The last part is the place of the call.
type Rank = (Reverse<usize>, u8, usize);

/// What a search asks about a call. There are few different values, so a search looks at few sets and not at all calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Class {
    pub(super) kind: Kind,
    pub(super) is_hosted: bool,
    pub(super) is_decided: bool,
    pub(super) has_id: bool,
}

/// The open calls for each `call_id`.
#[derive(Debug, Default)]
pub(super) struct OpenCalls<'a> {
    calls: HashMap<&'a str, BTreeMap<Class, BTreeSet<Rank>>>,
}

impl<'a> OpenCalls<'a> {
    pub(super) fn insert(&mut self, call: &Occurrence<'a>, index: usize) {
        let classes = self.calls.entry(call.call_id).or_default();
        let (class, rank) = key(call, index);
        classes.entry(class).or_default().insert(rank);
    }

    /// False when the call is not here.
    pub(super) fn remove(&mut self, call: &Occurrence<'a>, index: usize) -> bool {
        let (class, rank) = key(call, index);
        let classes = self.calls.get_mut(call.call_id);
        let calls = classes.and_then(|classes| classes.get_mut(&class));
        calls.is_some_and(|calls| calls.remove(&rank))
    }

    /// The first call of the classes that fit.
    pub(super) fn first(&self, call_id: &str, fits: impl Fn(&Class) -> bool) -> Option<usize> {
        let classes = self.calls.get(call_id)?.iter();
        let fitting = classes.filter(|(class, _)| fits(class));
        let first = fitting.filter_map(|(_, calls)| calls.first()).min();
        first.map(|(_, _, index)| *index)
    }
}

fn key(call: &Occurrence<'_>, index: usize) -> (Class, Rank) {
    let class = Class {
        kind: call.kind,
        is_hosted: call.is_hosted,
        is_decided: call.is_decided,
        has_id: call.id.is_some(),
    };
    let order = match call.kind {
        Kind::Host => 0,
        Kind::Plain => 1,
        Kind::Approval | Kind::Hosted if call.is_decided => 1,
        Kind::Approval | Kind::Hosted => 2,
    };
    (class, (Reverse(call.turn), order, index))
}
