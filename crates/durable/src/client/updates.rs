//! The answer of a turn while the agent writes it, and the stop of the turn.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use futures_util::Stream;
use futures_util::stream::unfold;
use tokio::time::{Instant, timeout};

use super::RunHandle;
use crate::journal::TurnKey;
use crate::live::{LiveChannel, LiveEvent, LiveKind};

/// One call of the store.
const CALL: Duration = Duration::from_secs(10);
/// Between the run and the cursor of the store. A reader that comes back must not take an older run for its own.
const BORDER: char = '/';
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
    /// The stream ends with [`LiveKind::Ended`]. It also ends when the answer is in the state, and when nothing came for the time of
    /// [`Polling`](super::Polling). So call [`answer`](Self::answer) after it in each case. Without a
    /// [channel](super::DurableClient::with_live) it has no event. Only a text that is no cursor gives an error.
    ///
    /// After a second [`LiveKind::Started`] a reader throws away the text from before. A run that is over cannot write into the text
    /// of a new one.
    pub fn updates(
        &self,
        after: Option<String>,
    ) -> impl Stream<Item = Result<LiveUpdate>> + Send + use<> {
        let (run, cursor) = after.map_or((None, None), |after| match after.split_once(BORDER) {
            Some((run, cursor)) => (Some(run.to_owned()), Some(cursor.to_owned())),
            None => (None, Some(after)),
        });
        let reader = self.client.live.clone().map(|channel| Reader {
            channel,
            turn: self.key(),
            handle: self.clone(),
            cursor,
            run,
            page: VecDeque::new(),
            is_answered: false,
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

struct Reader {
    channel: Arc<dyn LiveChannel>,
    turn: TurnKey,
    handle: RunHandle,
    cursor: Option<String>,
    /// The run whose events count.
    run: Option<String>,
    page: VecDeque<(String, LiveEvent)>,
    /// The answer is there, so an empty page is the end.
    is_answered: bool,
    last_news: Instant,
}

impl Reader {
    async fn next(&mut self) -> Option<Result<LiveUpdate>> {
        loop {
            while let Some((cursor, event)) = self.page.pop_front() {
                self.cursor = Some(cursor.clone());
                if self.counts(&event) {
                    let cursor = format!("{}{BORDER}{cursor}", event.run);
                    let kind = event.kind;
                    return Some(Ok(LiveUpdate { cursor, kind }));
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
                _ if self.is_answered => return None,
                _ => {
                    // The last events can come between the read and this look, so one more read follows.
                    let look = timeout(CALL, self.handle.look()).await;
                    self.is_answered = matches!(look, Ok(Ok(Some(_))));
                    if !self.is_answered {
                        if self.last_news.elapsed() >= self.handle.client.polling.limit {
                            return None;
                        }
                        tokio::time::sleep(PAUSE).await;
                    }
                }
            }
        }
    }

    /// A worker that lost its turn can still write. Its events are not for the reader after the next run started.
    fn counts(&mut self, event: &LiveEvent) -> bool {
        let is_new = self.run.is_none() || matches!(event.kind, LiveKind::Started);
        if is_new {
            self.run = Some(event.run.clone());
        }
        self.run.as_ref() == Some(&event.run)
    }
}
