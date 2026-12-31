//! The answer of a turn while the agent writes it, and the stop of the turn.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use futures_util::Stream;
use futures_util::stream::unfold;
use tokio::time::{Instant, timeout};

use super::RunHandle;
use super::handle::TurnEnd;
use crate::journal::TurnKey;
use crate::live::{LiveChannel, LiveEvent, LiveKind};

/// One call of the store.
const CALL: Duration = Duration::from_secs(10);
/// Between the run and the cursor of the store. A reader that comes back must not take an older run for its own.
const BORDER: char = '/';
/// Between the place of the run and its id.
const ORDER: char = '.';
/// Between two reads without a new event.
const PAUSE: Duration = Duration::from_millis(100);

/// One event of a turn, for a reader.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct LiveUpdate {
    /// Give it to [`RunHandle::updates`] to go on after this event.
    pub cursor: String,
    /// What happened.
    pub kind: LiveKind,
}

impl RunHandle {
    /// The parts of the answer while the agent writes them. `after`: the cursor of the last event that the reader has.
    ///
    /// The stream ends with [`LiveKind::Ended`], and then the answer of this run is in the state. It also ends without it: when the
    /// answer is there and the event got lost, when the saved answer comes from a run that wrote no end, and when nothing came for the
    /// time of [`Polling`](super::Polling). So call [`answer`](Self::answer) after it in each case. Without a
    /// [channel](super::DurableClient::with_live) it has no event. Only a text that is no cursor gives an error.
    ///
    /// After a second [`LiveKind::Started`] a reader throws away the text from before. It also comes when the store does not have the
    /// start of the new run any more, and then [`LiveKind::Missing`] follows. An older run cannot write into the text of a new one.
    pub fn updates(
        &self,
        after: Option<String>,
    ) -> impl Stream<Item = Result<LiveUpdate>> + Send + use<> {
        let (run, cursor) = after.map_or((None, None), |after| match after.split_once(BORDER) {
            Some((run, cursor)) => (Some(Run::read(run)), Some(cursor.to_owned())),
            None => (None, Some(after)),
        });
        let reader = self.client.live.clone().map(|channel| Reader {
            channel,
            turn: self.key(),
            handle: self.clone(),
            cursor,
            run,
            ready: VecDeque::new(),
            page: VecDeque::new(),
            end: None,
            answered: None,
            last_news: Instant::now(),
        });
        unfold(reader, |reader| async {
            let mut reader = reader?;
            let next = reader.next().await?;
            let is_last = !matches!(&next, Ok(one) if !matches!(one.kind, LiveKind::Ended));
            Some((next, (!is_last).then_some(reader)))
        })
    }

    /// Asks the worker to stop the turn. The running calls end at once, and the results of finished tools stay in the conversation.
    /// The answer has an error with the code `Cancelled`.
    ///
    /// A stop before the turn starts is good, too. A second one, or one after the end, changes nothing. When the worker does not
    /// answer, the turn can still end with its answer.
    ///
    /// # Errors
    ///
    /// The client has no [channel](super::DurableClient::with_live), or the channel does not answer.
    pub async fn stop(&self) -> Result<()> {
        let Some(live) = &self.client.live else {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "To stop a durable turn, the client and the worker need the same live channel.",
            ));
        };
        let stopped = timeout(CALL, live.stop(&self.key())).await;
        stopped.unwrap_or_else(|_| {
            Err(Error::new(
                ErrorKind::TimedOut,
                "The live channel does not answer.",
            ))
        })
    }

    /// The worker uses the same address.
    fn key(&self) -> TurnKey {
        TurnKey::new(self.entity.to_string(), self.correlation_id.as_str())
    }
}

/// One run of a turn, and its place among the others.
struct Run {
    order: u64,
    id: String,
}

impl Run {
    fn read(text: &str) -> Self {
        let parts = text.split_once(ORDER);
        let parts = parts.and_then(|(order, id)| Some((order.parse().ok()?, id)));
        let (order, id) = parts.unwrap_or((0, text));
        Self {
            order,
            id: id.to_owned(),
        }
    }

    /// The place of a reader in this run.
    fn cursor(&self, cursor: &str) -> String {
        format!("{}{ORDER}{}{BORDER}{cursor}", self.order, self.id)
    }
}

struct Reader {
    channel: Arc<dyn LiveChannel>,
    turn: TurnKey,
    handle: RunHandle,
    cursor: Option<String>,
    /// The run whose events count.
    run: Option<Run>,
    /// Events that the reader gets before the next one of the page.
    ready: VecDeque<LiveUpdate>,
    page: VecDeque<(String, LiveEvent)>,
    /// The end of the run. The worker sends it before the scheduler has the state, so the reader gets it when the answer is there.
    end: Option<RunEnd>,
    /// The answer is there, so an empty page is the end.
    answered: Option<TurnEnd>,
    last_news: Instant,
}

/// The end of a run, and the digest of its answer.
struct RunEnd {
    update: LiveUpdate,
    answer: Option<String>,
}

impl RunEnd {
    /// The answer of this run is the saved one, as far as anybody can see. A worker that lost its turn also comes to an end.
    fn is_of(&self, turn: &TurnEnd) -> bool {
        let answers = self.answer.as_ref().zip(turn.answer.as_ref());
        answers.is_none_or(|(own, saved)| own == saved)
    }
}

impl Reader {
    async fn next(&mut self) -> Option<Result<LiveUpdate>> {
        loop {
            if let Some(update) = self.ready.pop_front() {
                return Some(Ok(update));
            }
            if let Some((cursor, event)) = self.page.pop_front() {
                self.take(cursor, event);
                continue;
            }
            // The answer is often there already, and a read of the channel can wait.
            if self.end.is_some() && self.has_answer().await {
                let end = self.end.take();
                let end =
                    end.filter(|end| self.answered.as_ref().is_some_and(|turn| end.is_of(turn)));
                if let Some(end) = end {
                    return Some(Ok(end.update));
                }
            }
            let page = self.channel.read(&self.turn, self.cursor.as_deref());
            match timeout(CALL, page).await {
                Ok(Ok(page)) if !page.is_empty() => {
                    self.page = page.into();
                    self.last_news = Instant::now();
                }
                Ok(Err(error)) if error.kind() == ErrorKind::InvalidValue => {
                    return Some(Err(error));
                }
                _ if self.answered.is_some() => return None,
                _ => {
                    // The last events can come between the read and this look, so one more read follows.
                    if !self.has_answer().await {
                        if self.last_news.elapsed() >= self.handle.client.polling.limit {
                            return None;
                        }
                        tokio::time::sleep(PAUSE).await;
                    }
                }
            }
        }
    }

    async fn has_answer(&mut self) -> bool {
        if self.answered.is_none() {
            let look = timeout(CALL, self.handle.look_end()).await;
            self.answered = look.ok().and_then(Result::ok).flatten();
        }
        self.answered.is_some()
    }

    /// Makes one event ready for the reader. A worker that lost its turn can still write, and its events do not count.
    fn take(&mut self, cursor: String, event: LiveEvent) {
        let is_start = matches!(event.kind, LiveKind::Started);
        let mut order = event.order;
        let is_cut = match &self.run {
            None => false,
            Some(run) if run.id == event.run => {
                // The store can write events of its own, and it need not know the order.
                order = order.max(run.order);
                false
            }
            Some(run) if order > run.order || (is_start && order == run.order) => !is_start,
            Some(_) => {
                self.cursor = Some(cursor);
                return;
            }
        };
        let (id, answer) = (event.run, event.answer);
        let run = self.run.insert(Run { order, id });
        if is_cut {
            // The start is gone. The place is the one before this event, so a reader that comes back gets the event again.
            let place = run.cursor(self.cursor.as_deref().unwrap_or_default());
            let is_missing = matches!(event.kind, LiveKind::Missing);
            let kinds = [
                Some(LiveKind::Started),
                (!is_missing).then_some(LiveKind::Missing),
            ];
            let kinds = kinds.into_iter().flatten();
            self.ready.extend(kinds.map(|kind| LiveUpdate {
                cursor: place.clone(),
                kind,
            }));
        }
        let update = LiveUpdate {
            cursor: run.cursor(&cursor),
            kind: event.kind,
        };
        self.cursor = Some(cursor);
        self.end = None;
        if matches!(update.kind, LiveKind::Ended) {
            self.end = Some(RunEnd { update, answer });
        } else {
            self.ready.push_back(update);
        }
    }
}
