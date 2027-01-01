//! Starts a new answer: for a caller who waits, or in the background.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use agent_framework_core::StopToken;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_hosting::{HostError, HostResult, Journal, OpenSession, Owner, Seat, Work};
use futures_util::{FutureExt as _, StreamExt as _, stream};
use serde_json::Value;
use tracing::Instrument as _;

use super::approvals::{self, Origins};
use super::job::{Job, Place, Reader};
use super::kept::{EndAtDrop, Kept, Record, size_of};
use super::{ResponseReader, ResponsesReply, ResponsesServer, failed};
use crate::responses::{ResponseEvent, ResponseEvents};

/// The events of a journal. When the reader is so slow that events are gone, the stream ends without a last event, and the reader can
/// read the finished answer.
pub(super) fn replay(journal: &Journal<ResponseEvent>, from: u64) -> ResponseReader {
    let events = stream::unfold(journal.read(from), |mut reader| async move {
        let Ok(event) = reader.next().await else {
            tracing::debug!("the reader wants events that are gone");
            return None;
        };
        Some((event?, reader))
    });
    ResponseReader(events.boxed())
}

/// Makes an error of a panic, so the caller gets the same last event as after each other failure.
///
/// The session and the events are not used for another run after it. The panic itself is on the error output of the program.
async fn caught<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    let end = AssertUnwindSafe(work).catch_unwind().await;
    end.unwrap_or_else(|_| {
        let text = "The agent stopped in the middle of its work.";
        Err(Error::new(ErrorKind::Agent, text))
    })
}

/// A new answer that is about to run.
pub(super) struct Answer {
    pub(super) server: ResponsesServer,
    pub(super) owner: Owner,
    pub(super) id: String,
    pub(super) input: Vec<Value>,
    pub(super) stop: StopToken,
}

impl Answer {
    /// Opens the session and checks what the run needs from it.
    async fn open(&self, job: &mut Job) -> HostResult<OpenSession> {
        let failed = |error: Error| HostError::from_run(&error);
        let session = job.open().await.map_err(failed)?;
        let Some(session) = session else {
            approvals::check_without_session(&mut job.messages)?;
            let text = "The response of `previous_response_id` was not found.";
            return Err(HostError::invalid(text)
                .with_code("previous_response_not_found")
                .with_param("previous_response_id"));
        };
        let older = match &job.place {
            Place::After(older) => Some(older.session_id()),
            Place::New | Place::Conversation => None,
        };
        let origins = approvals::bind(session.session(), &mut job.messages, older)?;
        self.close(job, origins).await?;
        Ok(session)
    }

    /// Closes the questions that this request answers, for all branches at once.
    async fn close(&self, job: &Job, origins: Origins) -> HostResult<()> {
        let failed = |error: Error| HostError::from_run(&error);
        let mut sessions = Vec::new();
        // All requests take the sessions in the order of their ids, so no two of them wait for each other.
        for (from, ids) in origins {
            let key = job.agent.key(&self.owner, &from).map_err(failed)?;
            let session = job.agent.open_known(&key, &job.stop).await;
            let Some(session) = session.map_err(failed)? else {
                return Err(approvals::gone(&ids));
            };
            approvals::close(session.session(), ids)?;
            sessions.push(session);
        }
        for session in &sessions {
            session.save().await.map_err(failed)?;
        }
        Ok(())
    }

    /// Keeps the answer. One that is larger than all answers together can be stays out, and its caller gets it all the same.
    fn keep(&self, agent: &str, record: Arc<Record>, input: Vec<Value>) {
        let input_bytes = size_of(&input);
        let bytes = input_bytes.saturating_add(record.bytes());
        if bytes > self.server.settings.answers_bytes {
            tracing::warn!(bytes, "an answer is too large and is not kept");
            return;
        }
        let stop = self.stop.clone();
        let kept = Kept::new(agent.to_owned(), record, input, input_bytes, stop);
        self.server.answers.put(self.key(), Arc::new(kept));
    }

    fn key(&self) -> (Owner, String) {
        (self.owner.clone(), self.id.clone())
    }

    /// The caller waits. The run has a task of its own, so it can save its session when the caller goes away.
    pub(super) async fn in_front(
        mut self,
        mut job: Job,
        mut events: ResponseEvents,
        streams: bool,
        keeps: bool,
    ) -> HostResult<ResponsesReply> {
        if !streams {
            events = events.quiet();
        }
        let session = self.open(&mut job).await?;
        let agent = job.agent.name().to_owned();
        let input = std::mem::take(&mut self.input);
        let (result, finished) = tokio::sync::oneshot::channel();
        let work = Work::start(self.stop.clone(), |out| async move {
            let reader = Reader::Caller(out);
            reader.tell(events.start()).await;
            let end = caught(Box::pin(job.run(&session, &mut events, &reader))).await;
            // The next request can go on now.
            drop(session);
            let error = end.as_ref().err().filter(|_| !streams).map(failed);
            let last = if end.is_err() && self.stop.is_stopped() {
                events.cancel()
            } else {
                events.finish_with(end)
            };
            if keeps && error.is_none() {
                let record = Record::new(events.answer().clone(), None);
                record.measure();
                self.keep(&agent, Arc::new(record), input);
            }
            let answer = error.map_or_else(|| Ok(events.answer().clone()), Err);
            // Nobody waits for the answer when the caller reads events.
            let _ = result.send(answer);
            reader.tell(last).await;
        });
        if streams {
            let events = work.filter_map(|event| std::future::ready(event.ok()));
            return Ok(ResponsesReply::Events(ResponseReader(events.boxed())));
        }
        // The work stops when this call is dropped.
        let _work = work;
        let answer = finished.await.map_err(|_| HostError::internal())??;
        Ok(ResponsesReply::Done(Value::Object(answer)))
    }

    /// The run goes on without the caller.
    pub(super) async fn in_background(
        mut self,
        mut job: Job,
        events: ResponseEvents,
        streams: bool,
        seat: Seat,
    ) -> HostResult<ResponsesReply> {
        if size_of(&self.input) > self.server.settings.answers_bytes {
            // The caller could never read the answer.
            let text = "The input is too large for an answer in the background.";
            return Err(HostError::invalid(text).with_param("input"));
        }
        // A conversation can be busy, and the caller of an answer in the background does not wait.
        let early = match job.place {
            Place::Conversation => None,
            _ => Some(self.open(&mut job).await?),
        };
        let mut events = events.with_queue();
        let first = events.start();
        let journal = Journal::new(self.server.settings.events);
        let begin = first.first().and_then(|event| event.data().get("response"));
        let begin = begin.cloned().unwrap_or_default();
        let record = Arc::new(Record::new(JsonMap::new(), Some(journal.clone())));
        record.note(first);
        let input = std::mem::take(&mut self.input);
        self.keep(job.agent.name(), Arc::clone(&record), input);
        let task = async move {
            let end = EndAtDrop(Arc::clone(&record));
            let reader = Reader::Record(Arc::clone(&record));
            let run = async {
                let session = match early {
                    Some(session) => Ok(session),
                    None => self.open(&mut job).await,
                };
                // The caller reads its text in the last event.
                let wrong = |error: HostError| {
                    let text = "The server refused the run.";
                    Error::new(ErrorKind::AgentInvalidRequest, text).with_source(error)
                };
                let session = session.map_err(wrong)?;
                job.run(&session, &mut events, &reader).await
            };
            let result = caught(Box::pin(run)).await;
            let last = if result.is_err() && self.stop.is_stopped() {
                events.cancel()
            } else {
                events.finish_with(result)
            };
            // Who sees the end can start the next answer.
            drop(seat);
            reader.tell(last).await;
            drop(end);
            record.measure();
            self.server.answers.weigh_again(&self.key());
        };
        tokio::spawn(task.in_current_span());
        Ok(if streams {
            ResponsesReply::Events(replay(&journal, 0))
        } else {
            ResponsesReply::Accepted(begin)
        })
    }
}
