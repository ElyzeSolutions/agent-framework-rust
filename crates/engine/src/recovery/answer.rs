//! The answers that wait behind a gate, and what a change of a check does to each of them.

use std::fmt;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::types::{Message, Role};

use crate::contents::open_calls;

/// The messages of an answer that waits behind a [`SaveGate`](super::SaveGate). All copies are the same answer, so a save finds what
/// the check made of it.
#[derive(Clone)]
pub struct HeldAnswer(Arc<Mutex<Answer>>);

struct Answer {
    messages: Vec<Message>,
    is_changed: bool,
    part: Part,
}

/// What a save writes. The same message can be in saves of different kinds, and each kind has the whole output.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The answers of several runs together. Each of these runs has a save of its own.
    Sum,
    /// The answer of one run.
    Run,
    /// The answer of one model call. The results between the calls are in other saves.
    Call,
}

impl HeldAnswer {
    /// The answer of a run that nobody checked yet.
    #[must_use]
    pub fn new(messages: Vec<Message>) -> Self {
        Self::make(messages, Part::Run)
    }

    /// The final answer of several runs, for a loop. The answers of the runs wait behind the gate too.
    #[must_use]
    pub fn sum(messages: Vec<Message>) -> Self {
        Self::make(messages, Part::Sum)
    }

    /// The answer of one model call, for a history that is saved after each call.
    #[must_use]
    pub fn call(messages: Vec<Message>) -> Self {
        Self::make(messages, Part::Call)
    }

    fn make(messages: Vec<Message>, part: Part) -> Self {
        Self(Arc::new(Mutex::new(Answer {
            messages,
            is_changed: false,
            part,
        })))
    }

    /// The messages as they are now.
    #[must_use]
    pub fn messages(&self) -> Vec<Message> {
        self.lock().messages.clone()
    }

    /// The messages that the check put in place of the first ones. `None`: the answer is as it was.
    #[must_use]
    pub fn changed(&self) -> Option<Vec<Message>> {
        let answer = self.lock();
        answer.is_changed.then(|| answer.messages.clone())
    }

    /// True when the run goes on after this answer, because the model asked for tools.
    pub(super) fn has_calls(&self) -> bool {
        !open_calls(&self.lock().messages).is_empty()
    }

    fn change(&self, messages: &[Message]) {
        let mut answer = self.lock();
        answer.messages = messages.to_vec();
        answer.is_changed = true;
    }

    fn is(&self, messages: &[Message]) -> bool {
        are_same(&self.lock().messages, messages)
    }

    /// The last place where these messages have the answer in one piece.
    fn place_in(&self, messages: &[Message]) -> Option<Range<usize>> {
        let part = &self.lock().messages;
        if part.is_empty() {
            return None;
        }
        let mut pieces = messages.windows(part.len());
        let start = pieces.rposition(|piece| are_same(piece, part))?;
        Some(start..start + part.len())
    }

    fn is_all_in(&self, messages: &[Message]) -> bool {
        let is_there = |one: &Message| messages.iter().any(|other| is_same(one, other));
        self.lock().messages.iter().all(is_there)
    }

    fn lock(&self) -> MutexGuard<'_, Answer> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Without the messages: they wait because perhaps nobody may read them.
impl fmt::Debug for HeldAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let answer = self.lock();
        f.debug_struct("HeldAnswer")
            .field("messages", &answer.messages.len())
            .field("is_changed", &answer.is_changed)
            .finish()
    }
}

/// True when both say the same. The answer of an agent also names its author, and a save of a model call does not know it.
pub(super) fn is_same(one: &Message, other: &Message) -> bool {
    one.role == other.role && one.contents == other.contents
}

fn are_same(some: &[Message], others: &[Message]) -> bool {
    some.len() == others.len()
        && some
            .iter()
            .zip(others)
            .all(|(one, other)| is_same(one, other))
}

/// Puts the allowed messages in place of the ones that the check has seen.
pub(super) fn change_all(answers: &[&HeldAnswer], seen: &[Message], allowed: &[Message]) {
    for part in [Part::Sum, Part::Run, Part::Call] {
        let answers = answers.iter().copied();
        let answers: Vec<_> = answers.filter(|one| one.lock().part == part).collect();
        let (whole, others): (Vec<_>, Vec<_>) = answers.into_iter().partition(|one| one.is(seen));
        if part == Part::Call && whole.is_empty() {
            change_calls(&others, seen, allowed);
            continue;
        }
        let parts = others.iter().filter(|one| one.place_in(seen).is_some());
        let parts: Vec<_> = parts.collect();
        // The whole answer has all that is allowed, so a part of it that waits too must not keep a refused text.
        for part in &parts {
            part.change(&[]);
        }
        for answer in &whole {
            answer.change(allowed);
        }
        if let (true, Some(last)) = (whole.is_empty(), parts.last().copied().or(others.last())) {
            last.change(allowed);
        }
    }
}

/// The check saw the whole run, and each save has the answer of one model call. The histories get what is between the calls from other
/// saves, so no save may write all allowed messages.
fn change_calls(answers: &[&HeldAnswer], seen: &[Message], allowed: &[Message]) {
    // From the end: the same text can also be in a call that was saved before.
    let mut end = seen.len();
    let mut places = Vec::new();
    for answer in answers.iter().rev() {
        let before = seen.get(..end).and_then(|before| answer.place_in(before));
        if let Some(place) = &before {
            end = place.start;
        }
        places.extend(
            before
                .or_else(|| answer.place_in(seen))
                .map(|place| (answer, place)),
        );
    }
    let Some(((last, place), earlier)) = places.split_first() else {
        // Something between the call and the check gave the text another form. The last call has the last text.
        if let Some(last) = answers.last() {
            last.change(rest_of(allowed, seen, seen.len().saturating_sub(1)));
        }
        return;
    };
    let roles = |messages: &[Message]| -> Vec<Role> {
        messages.iter().map(|one| one.role.clone()).collect()
    };
    if roles(seen) == roles(allowed) {
        for (answer, place) in &places {
            answer.change(allowed.get(place.clone()).unwrap_or_default());
        }
        return;
    }
    // Nobody knows which allowed message comes from which call. A call that is still there stays, and the last one has the rest.
    for (answer, _) in earlier {
        if !answer.is_all_in(allowed) {
            answer.change(&[]);
        }
    }
    last.change(rest_of(allowed, seen, place.start));
}

/// The allowed messages behind the ones that other saves have: the same ones as before this place, and all up to the last result.
fn rest_of<'a>(allowed: &'a [Message], seen: &[Message], place: usize) -> &'a [Message] {
    let both = seen.iter().take(place).zip(allowed);
    let same = both.take_while(|(one, other)| is_same(one, other)).count();
    let result = allowed.iter().rposition(|one| one.role == Role::TOOL);
    let start = result.map_or(same, |result| same.max(result + 1));
    allowed.get(start..).unwrap_or_default()
}
