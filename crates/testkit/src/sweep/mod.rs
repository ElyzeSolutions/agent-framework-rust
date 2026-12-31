//! Ends a run at each of its steps, and checks what the model gets later.
//!
//! A service refuses a call without its result and a result without its call. A run can end between the two: a person stops it, its
//! reader leaves, or the history cannot be written. Then a conversation can be broken for ever, because each later request has it.

#![expect(clippy::panic, reason = "only tests call this")]

mod chat;
mod troubles;

use std::sync::Arc;

use agent_framework_agent::ChatAgentBuilder;
use agent_framework_core::HistoryStore;
use agent_framework_core::types::Message;
use futures_util::future::join_all;
use futures_util::stream::{self, StreamExt};

pub use troubles::{TroubledHistory, WriteTrouble, WriteTroubles};

use chat::{Chat, Way, asks, uses_tool};

use crate::say;

/// So many conversations run at the same time.
const AT_ONCE: usize = 128;

/// The place of a history for one conversation.
pub struct SweptPlace {
    open: Box<dyn Fn() -> Arc<dyn HistoryStore>>,
    troubles: WriteTroubles,
}

impl SweptPlace {
    /// `open` gives the store as another process opens it. The place asks the troubles before each of its writes.
    pub fn new<S: HistoryStore + 'static>(
        troubles: &WriteTroubles,
        open: impl Fn() -> S + 'static,
    ) -> Self {
        Self {
            open: Box::new(move || Arc::new(open())),
            troubles: troubles.clone(),
        }
    }
}

/// How a run ends before its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// The program stops the run at an event and reads its error.
    Stop,
    /// The reader drops the stream at an event.
    Drop,
    /// A write goes wrong, and all writes after it in this run.
    Write(WriteTrouble),
}

type Change = Arc<dyn Fn(ChatAgentBuilder) -> ChatAgentBuilder>;

/// Ends a run at each event and at each write. Three later runs then go well, each one in a new process: a new question, the approval
/// of a person when the session waits for one, and one more question. Each request must be one that a service accepts.
///
/// The conversation has older turns, also with a call that nobody approved.
pub struct HistorySweep<F> {
    place: F,
    change: Option<Change>,
}

impl<F: AsyncFn() -> SweptPlace> HistorySweep<F> {
    /// `place` makes a new place without messages.
    pub fn new(place: F) -> Self {
        Self {
            place,
            change: None,
        }
    }

    /// Changes the agent, for example its compaction. The history can then miss messages, so the sweep does not look for all of them.
    #[must_use]
    pub fn agent(
        mut self,
        change: impl Fn(ChatAgentBuilder) -> ChatAgentBuilder + 'static,
    ) -> Self {
        self.change = Some(Arc::new(change));
        self
    }

    /// Runs all cases.
    ///
    /// # Panics
    ///
    /// A service would refuse a request, or the history has a message two times.
    pub async fn check(&self) {
        let ends = [End::Stop, End::Drop].into_iter();
        let ends = ends.chain(WriteTrouble::ALL.map(End::Write));
        let ways = ends.flat_map(|end| {
            // Only after an error does the person send the same message again.
            let is_error = matches!(end, End::Write(_));
            let ways = Way::all().filter(move |way| is_error || !way.sends_again);
            ways.map(move |way| (end, way))
        });
        let ways: Vec<_> = ways.collect();
        let steps = ways.iter().map(|(end, way)| self.steps(*end, *way));
        let steps = join_all(steps).await;
        let cases = ways.into_iter().zip(steps).flat_map(|((end, way), steps)| {
            (1..=steps).map(move |number| self.ends_at(end, way, number))
        });
        // Some cases wait for a time limit. So many of them wait together.
        let cases = stream::iter(cases).buffer_unordered(AT_ONCE);
        cases.collect::<()>().await;
    }

    /// The number of events or writes in a run that nothing ends.
    async fn steps(&self, end: End, way: Way) -> usize {
        let name = format!("{end:?} {way:?}");
        let mut chat = self.after_older_turns(way, name).await;
        let steps = chat.run_to(end, usize::MAX).await;
        assert!(steps > 0, "{}: nothing happened", chat.name);
        steps
    }

    async fn after_older_turns(&self, way: Way, name: String) -> Chat {
        let place = (self.place)().await;
        let mut chat = Chat::new(place, way, self.change.clone(), name);
        chat.older_turns().await;
        chat
    }

    /// One conversation with a run that ends at this step.
    async fn ends_at(&self, end: End, way: Way, number: usize) {
        let name = format!("{end:?} {number} {way:?}");
        let mut chat = self.after_older_turns(way, name).await;
        let steps = chat.run_to(end, number).await;
        assert!(steps >= number, "{}: the run has no such step", chat.name);
        let has_started = chat.count("quick") > 0;
        let is_write = matches!(end, End::Write(_));
        if is_write && way.sends_again {
            let answers = vec![uses_tool("again"), say("good").into()];
            chat.run(Message::user("work"), answers).await;
        }
        let answers = vec![uses_tool("next"), say("good").into()];
        chat.run(Message::user("next"), answers).await;
        if let Some(yes) = chat.yes() {
            let answers = vec![uses_tool("later"), say("fine").into()];
            chat.run(yes, answers).await;
            assert_eq!(chat.count("asks"), 1, "{}: the approved call", chat.name);
        }
        chat.run(Message::user("more"), vec![say("ok").into()])
            .await;
        assert!(chat.count("asks") <= 1, "{}", chat.name);
        if !is_write && !way.has_approval {
            let expected = 1 + usize::from(has_started);
            assert_eq!(chat.count("quick"), expected, "{}", chat.name);
        }
        let is_whole = !is_write && self.change.is_none();
        chat.check_history(is_whole).await;
    }
}

/// The person never answers a request. A new one takes its place, but the history keeps the calls of the old one.
///
/// # Panics
///
/// A service would refuse a request.
pub async fn check_forgotten_calls(place: impl AsyncFn() -> SweptPlace) {
    for way in Way::all().filter(|way| way.has_approval) {
        let mut chat = Chat::new(place().await, way, None, format!("{way:?}"));
        for number in 1..4 {
            let answers = vec![uses_tool(&format!("free{number}")), asks(number)];
            chat.run(Message::user("work"), answers).await;
        }
        assert_eq!((chat.count("quick"), chat.count("asks")), (3, 0));
        let Some(yes) = chat.yes() else {
            panic!("{}: nothing waits", chat.name);
        };
        let answers = vec![uses_tool("later"), say("fine").into()];
        chat.run(yes, answers).await;
        assert_eq!((chat.count("quick"), chat.count("asks")), (5, 1));
        chat.run(Message::user("more"), vec![say("ok").into()])
            .await;
    }
}
