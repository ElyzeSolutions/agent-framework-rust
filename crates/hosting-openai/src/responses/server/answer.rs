//! Starts a new answer: for a caller who waits, or in the background.

use std::sync::Arc;

use agent_framework_core::StopToken;
use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_hosting::{HostError, HostResult, Journal, OpenSession, Owner, Work};
use futures_util::StreamExt as _;
use futures_util::stream;
use serde_json::Value;
use tokio::sync::OwnedSemaphorePermit;
use tracing::Instrument as _;

use super::approvals::{self, Origins};
use super::job::{Job, Place, Reader};
use super::kept::{EndAtDrop, Kept, Record};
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

    fn keep(&self, agent: &str, record: Arc<Record>, input: Vec<Value>) {
        let kept = Kept::new(agent.to_owned(), record, input, self.stop.clone());
        let key = (self.owner.clone(), self.id.clone());
        self.server.answers.put(key, Arc::new(kept));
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
            let end = job.run(&session, &mut events, &reader).await;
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
                self.keep(&agent, Arc::new(record), input);
            }
            let answer = error.map_or_else(|| Ok(events.answer().clone()), Err);
            // Nobody waits for the answer when the caller reads events.
            let _ = result.send(answer);
            reader.tell(last).await;
        });
        if streams {
            // A panic ends the stream without a last event. The log has it.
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
        permit: OwnedSemaphorePermit,
    ) -> HostResult<ResponsesReply> {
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
            let reader = Reader::Record(record);
            let session = match early {
                Some(session) => Ok(session),
                None => self.open(&mut job).await,
            };
            let result = match session {
                Ok(session) => job.run(&session, &mut events, &reader).await,
                Err(error) => Err(Error::new(ErrorKind::AgentInvalidRequest, error.message)),
            };
            let last = if result.is_err() && self.stop.is_stopped() {
                events.cancel()
            } else {
                events.finish_with(result)
            };
            // Who sees the end can start the next answer.
            drop(permit);
            reader.tell(last).await;
            drop(end);
        };
        tokio::spawn(task.in_current_span());
        Ok(if streams {
            ResponsesReply::Events(replay(&journal, 0))
        } else {
            ResponsesReply::Accepted(begin)
        })
    }
}
