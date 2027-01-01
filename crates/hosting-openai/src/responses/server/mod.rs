//! The Responses API without a web framework.

mod answer;
mod approvals;
mod job;
mod kept;
mod request;

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use agent_framework_core::types::{Error, JsonMap};
use agent_framework_core::{StopToken, Values};
use agent_framework_hosting::{
    AgentState, Agents, HostError, HostResult, Owner, Seat, Seats, Shelf, ShelfLimits,
};
use futures_util::stream::BoxStream;
use futures_util::{Stream, StreamExt as _};
use serde_json::Value;

use self::answer::{Answer, replay};
use self::job::{Job, Place, Talk};
use self::kept::Kept;
use self::request::{Choice, Request};
#[cfg(feature = "workflows")]
use super::StepRule;
use super::{
    Continuation, MediaRule, ResponseEvent, ResponseEvents, ResponseHead, create_response_id,
};
use crate::AllowedOptions;
use crate::conversations::{ConversationStore, unknown};
use crate::items::id_of;
use crate::page::{Page, deleted, list};

/// The settings of a [`ResponsesServer`].
#[derive(Debug, Clone)]
pub struct ResponsesSettings {
    /// The options of a caller that reach the run.
    pub allowed: AllowedOptions,
    /// How many answers the server keeps for all owners together, and how long after their last use. An owner with many answers loses the
    /// own old ones, and an answer that still runs never makes room. When nobody uses it for too long, it goes away and its run stops.
    pub answers: ShelfLimits,
    /// The most bytes of all answers together, as JSON with their inputs and events. Above it, the owner with the most bytes loses the
    /// answer that was not used for the longest time.
    ///
    /// An answer that is larger alone still reaches its caller, but the server does not keep it. In the background, an input that is too
    /// large is an error, and an answer that got too large stays until the next one comes.
    pub answers_bytes: usize,
    /// How many answers of one owner can run in the background at the same time. One more gets the status 429.
    pub background: usize,
    /// How many answers of all owners together can run in the background. It counts as at least `background`.
    pub background_all: usize,
    /// The most bytes of the events of an answer in the background. The oldest events go away first.
    pub events: usize,
    /// Whether an answer has items for the steps of a workflow.
    #[cfg(feature = "workflows")]
    pub steps: StepRule,
}

impl ResponsesSettings {
    /// What each run gets.
    #[cfg_attr(
        not(feature = "workflows"),
        expect(clippy::unused_self, reason = "only a feature has a setting for it")
    )]
    fn values(&self) -> Values {
        let values = Values::default();
        #[cfg(feature = "workflows")]
        if self.steps != StepRule::Hide {
            return values.with(agent_framework_workflows::ShowSteps);
        }
        values
    }
}

impl Default for ResponsesSettings {
    /// The options that tune the text, 1000 answers for one hour with 1 GiB together, 32 in the background for each owner and 128 for all, 1 MiB of events for each, and no steps of a workflow.
    fn default() -> Self {
        Self {
            allowed: AllowedOptions::default(),
            answers: ShelfLimits::default(),
            answers_bytes: 1024 * 1024 * 1024,
            background: 32,
            background_all: 128,
            events: 1024 * 1024,
            #[cfg(feature = "workflows")]
            steps: StepRule::Hide,
        }
    }
}

/// What the server gives for a new answer.
#[derive(Debug)]
pub enum ResponsesReply {
    /// The finished answer.
    Done(Value),
    /// The answer began and goes on in the background.
    Accepted(Value),
    /// The events. When the caller drops them, the run stops, except in the background.
    Events(ResponseReader),
}

/// The events of an answer.
pub struct ResponseReader(BoxStream<'static, ResponseEvent>);

impl std::fmt::Debug for ResponseReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ResponseReader")
    }
}

impl Stream for ResponseReader {
    type Item = ResponseEvent;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_next_unpin(context)
    }
}

type Answers = Shelf<(Owner, String), Arc<Kept>>;

fn answers(settings: &ResponsesSettings) -> Answers {
    let shelf = Answers::new(settings.answers).shared_by(|(owner, _)| Some(owner.clone()));
    // The places in the background limit the answers that run.
    shelf
        .keeping(|kept| kept.record.is_running())
        .weighing(settings.answers_bytes, |kept| kept.bytes())
}

fn seats(settings: &ResponsesSettings) -> Seats {
    Seats::new(settings.background, settings.background_all)
}

/// Answers requests with an agent, as the service of OpenAI does. A clone is the same server.
///
/// Each call has the [`Owner`] of the request. Answers, sessions and conversations belong to one owner, and for another one they are
/// not there.
///
/// - A request after `previous_response_id` goes on with a copy of the session of this answer, so two requests can go on after one.
/// - A request in a `conversation` goes on with its session. Requests in one conversation wait for each other. Without a
///   [`ConversationStore`] each id is a conversation, with one it must be there.
/// - An answer that a caller waits for stops when the caller goes away. One with `background` goes on.
#[derive(Clone)]
pub struct ResponsesServer {
    choice: Choice,
    settings: ResponsesSettings,
    talks: Option<Arc<dyn ConversationStore>>,
    answers: Arc<Answers>,
    background: Seats,
}

impl std::fmt::Debug for ResponsesServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResponsesServer")
            .field("choice", &self.choice)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

fn failed(error: &Error) -> HostError {
    HostError::from_run(error)
}

fn unknown_answer(id: &str) -> HostError {
    HostError::not_found(format!("Response '{id}' not found."))
}

impl ResponsesServer {
    /// This agent answers all requests.
    #[must_use]
    pub fn new(agent: AgentState) -> Self {
        Self::with_choice(Choice::Only(agent))
    }

    /// The request names the agent: in `agent`, or in `metadata.entity_id`.
    #[must_use]
    pub fn choosing(agents: Agents) -> Self {
        Self::with_choice(Choice::Named(agents))
    }

    fn with_choice(choice: Choice) -> Self {
        let settings = ResponsesSettings::default();
        Self {
            choice,
            talks: None,
            answers: Arc::new(answers(&settings)),
            background: seats(&settings),
            settings,
        }
    }

    /// Uses these settings. Call it before the first request.
    #[must_use]
    pub fn settings(mut self, settings: ResponsesSettings) -> Self {
        self.answers = Arc::new(answers(&settings));
        self.background = seats(&settings);
        self.settings = settings;
        self
    }

    /// Writes the items of an answer in a conversation into this store.
    #[must_use]
    pub fn conversations(mut self, store: Arc<dyn ConversationStore>) -> Self {
        self.talks = Some(store);
        self
    }

    /// Begins an answer.
    ///
    /// # Errors
    ///
    /// The request has a mistake, the older answer or the conversation is not there, too many answers run in the background, or the run
    /// failed before the caller got an event. The error is for the caller.
    pub async fn create(&self, owner: &Owner, body: &JsonMap) -> HostResult<ResponsesReply> {
        let Request {
            agent,
            mut run,
            after,
            in_background,
            keeps,
            model,
            input,
            echo,
        } = Request::read(body, &self.choice, &self.settings.allowed)?;
        let seat = if in_background {
            Some(self.seat(owner)?)
        } else {
            None
        };
        let id = create_response_id();
        let key = |id: &str| agent.key(owner, id).map_err(|error| failed(&error));
        let conversation = after.as_ref().filter(|after| after.is_conversation());
        let conversation = conversation.map(|talk| talk.id().to_owned());
        let talk = match &conversation {
            Some(id) => self.talk(owner, id).await?,
            None => None,
        };
        let stop = StopToken::new();
        let job = Job {
            place: match &after {
                None => Place::New,
                Some(Continuation::Response(older)) => Place::After(key(older)?),
                Some(Continuation::Conversation(_)) => Place::Conversation,
            },
            key: key(conversation.as_deref().unwrap_or(&id))?,
            // A conversation is there because somebody made it, so it goes on without the answer too.
            keeps: keeps || conversation.is_some(),
            agent: agent.clone(),
            messages: std::mem::take(&mut run.messages),
            options: run.options,
            values: self.settings.values(),
            input: input.clone(),
            talk,
            stop: stop.clone(),
        };
        let mut head = ResponseHead::new(id.clone(), conversation.as_deref());
        head.echo = echo;
        let events = ResponseEvents::new(head)
            .with_media(MediaRule::Show)
            .with_progress()
            .full()
            .with_model(model.unwrap_or_else(|| agent.name().to_owned()));
        #[cfg(feature = "workflows")]
        let events = events.with_steps(self.settings.steps);
        let answer = Answer {
            server: self.clone(),
            owner: owner.clone(),
            id,
            input,
            stop,
        };
        match seat {
            Some(seat) => answer.in_background(job, events, run.stream, seat).await,
            None => answer.in_front(job, events, run.stream, keeps).await,
        }
    }

    fn seat(&self, owner: &Owner) -> HostResult<Seat> {
        let seat = self.background.take(owner);
        seat.ok_or_else(|| HostError::busy("Too many answers run in the background."))
    }

    async fn talk(&self, owner: &Owner, id: &str) -> HostResult<Option<Talk>> {
        let Some(store) = &self.talks else {
            return Ok(None);
        };
        let found = store.get(owner, id).await;
        if found.map_err(|error| failed(&error))?.is_none() {
            return Err(unknown(id));
        }
        Ok(Some(Talk {
            store: Arc::clone(store),
            owner: owner.clone(),
            id: id.to_owned(),
        }))
    }

    fn kept(&self, owner: &Owner, id: &str) -> HostResult<Arc<Kept>> {
        let kept = self.answers.get(&(owner.clone(), id.to_owned()));
        kept.ok_or_else(|| unknown_answer(id))
    }

    /// Reads an answer. One that still runs has the items that it has up to now.
    ///
    /// # Errors
    ///
    /// The owner has no such answer.
    pub fn get(&self, owner: &Owner, id: &str) -> HostResult<Value> {
        Ok(self.kept(owner, id)?.record.answer())
    }

    /// Reads the events of an answer in the background again, and then the new ones. With `after`, only the events behind the one with
    /// this number.
    ///
    /// # Errors
    ///
    /// The owner has no such answer, or it did not run in the background.
    pub fn read_again(
        &self,
        owner: &Owner,
        id: &str,
        after: Option<u64>,
    ) -> HostResult<ResponseReader> {
        let kept = self.kept(owner, id)?;
        let journal = kept.record.journal.as_ref().ok_or_else(|| {
            HostError::invalid("Only an answer with `background` can be streamed again.")
                .with_param("stream")
        })?;
        Ok(replay(
            journal,
            after.map_or(0, |after| after.saturating_add(1)),
        ))
    }

    /// Stops an answer in the background, and gives it as it is after its end.
    ///
    /// # Errors
    ///
    /// The owner has no such answer, or it does not run in the background.
    pub async fn cancel(&self, owner: &Owner, id: &str) -> HostResult<Value> {
        let kept = self.kept(owner, id)?;
        let Some(journal) = &kept.record.journal else {
            return Err(HostError::invalid(format!(
                "Only background responses can be cancelled. Response '{id}' was not created with background=true."
            )));
        };
        if !kept.record.is_running() {
            return Err(HostError::invalid(format!(
                "Response '{id}' is already in a terminal state and cannot be cancelled."
            )));
        }
        kept.stop.stop("the caller cancelled the answer");
        // No event has this number, so this waits for the end.
        let _ = journal.read(u64::MAX).next().await;
        Ok(kept.record.answer())
    }

    /// Deletes an answer and the session after it. A running answer stops.
    ///
    /// # Errors
    ///
    /// The owner has no such answer, or the store of the sessions failed.
    pub async fn delete(&self, owner: &Owner, id: &str) -> HostResult<Value> {
        let kept = self.kept(owner, id)?;
        kept.stop.stop("the caller deleted the answer");
        if let Some(journal) = &kept.record.journal {
            // The run saves its session at the end, and that must not be after the deletion.
            let _ = journal.read(u64::MAX).next().await;
        }
        let agent = match &self.choice {
            Choice::Only(agent) => Some(agent),
            Choice::Named(agents) => agents.get(&kept.agent),
        };
        if let Some(agent) = agent {
            let key = agent.key(owner, id).map_err(|error| failed(&error))?;
            let gone = agent.session_store().delete(&key).await;
            gone.map_err(|error| failed(&error))?;
        }
        self.answers.remove(&(owner.clone(), id.to_owned()));
        Ok(deleted("response", id))
    }

    /// A page of the input of an answer, as items.
    ///
    /// # Errors
    ///
    /// The owner has no such answer.
    pub fn input_items(&self, owner: &Owner, id: &str, page: &Page) -> HostResult<Value> {
        let kept = self.kept(owner, id)?;
        let part = page.cut(&kept.input, id_of);
        Ok(list(&part.items, part.has_more))
    }
}
