//! The context providers of an agent, and the order in which they work.

mod filtered;
mod save;

use std::sync::Arc;

use agent_framework_core::transcript::{MessageList, Origin, Transcript};
use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message, Result};
use agent_framework_core::{
    ChatOptions, ContextProvider, FinishedTurn, History, HostNote, MessageFilter, Session, StateId,
    Turn, keys,
};
use agent_framework_engine::{HeldAnswer, HeldTurn, SaveGate};

pub use filtered::FilteredProvider;
pub use save::SavedPart;

use crate::outside::waiting_of;
use crate::{SessionHistory, remove_finished_approvals};

/// Who saves the history of a run, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum SaveMode {
    /// One time, after a good run.
    #[default]
    AtEnd,
    /// After each model call, before the tools of that call run. The loop does it.
    EachCall,
    /// The same, but the model service keeps the conversation too. The model gets no history from here.
    EachCallInService,
}

/// What ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum EndScope {
    /// A run that nobody repeats.
    #[default]
    Run,
    /// One of several runs for one request of a person. A provider that works once for each turn waits.
    Iteration,
    /// The last one of these runs. Only the providers that waited work now.
    Turn,
}

/// Facts about a run that decide whether the session keeps the messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ForRun {
    /// The caller gave a session.
    pub has_session: bool,
    /// The run goes on with a conversation that the model service has: a conversation id or a continuation token.
    pub continues: bool,
    /// The model service keeps the messages of this run.
    pub service_keeps: bool,
}

/// The context providers of an agent, in order.
///
/// Before the model works, they run in this order; after it, in the reverse order. Always one after the other. A copy shares the
/// providers.
#[derive(Clone, Default)]
pub struct Providers {
    list: Vec<Arc<dyn ContextProvider>>,
    /// Earlier runs whose saves still wait for a check. For this run they are history.
    waiting: Arc<[HeldTurn]>,
}

impl Providers {
    /// Takes the providers of an agent.
    ///
    /// # Errors
    ///
    /// - An id is empty, or two providers have the same id: they would share one state.
    /// - A provider has the id `in_memory` and is no history that saves the questions and the answers. The session keeps its messages
    ///   under this id when nobody else keeps them.
    pub fn new(providers: Vec<Arc<dyn ContextProvider>>) -> Result<Self> {
        let mut ids: Vec<_> = providers.iter().map(ContextProvider::id).collect();
        ids.sort_unstable();
        let refuse = |text| Err(Error::new(ErrorKind::InvalidValue, text));
        if ids.first().is_some_and(|id| id.is_empty()) {
            return refuse("A context provider needs an id.".to_owned());
        }
        let mut pairs = ids.iter().zip(ids.iter().skip(1));
        if let Some((id, _)) = pairs.find(|(one, next)| one == next) {
            return refuse(format!("Two context providers have the id '{id}'."));
        }
        let shared = providers.iter().find(|one| one.id() == keys::HISTORY);
        let is_whole = |own: &History| own.load || own.save_input && own.save_answers;
        if shared.is_some_and(|own| !own.as_history().is_some_and(is_whole)) {
            return refuse(format!(
                "The id '{}' is for a history that saves the input and the answers. Use another id.",
                keys::HISTORY
            ));
        }
        Ok(Self {
            list: providers,
            ..Self::default()
        })
    }

    /// The providers in order.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Arc<dyn ContextProvider>> {
        self.list.iter()
    }

    /// The histories in order.
    pub fn histories(&self) -> impl DoubleEndedIterator<Item = &History> {
        self.list.iter().filter_map(ContextProvider::as_history)
    }

    /// The memories of the agents that the providers can start, see [`Agent::state_ids`](agent_framework_core::Agent::state_ids).
    #[must_use]
    pub fn state_ids(&self) -> Vec<StateId> {
        self.list
            .iter()
            .flat_map(ContextProvider::state_ids)
            .collect()
    }

    /// The keys of a session in which the providers keep their state. An agent gives them as its
    /// [`provider_keys`](agent_framework_core::Agent::provider_keys).
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.iter().map(|one| one.id().to_owned()).collect()
    }

    /// The keys of a session with the messages of the histories. An agent gives them as its
    /// [`history_keys`](agent_framework_core::Agent::history_keys).
    #[must_use]
    pub fn history_keys(&self) -> Vec<String> {
        let ids = self.histories().map(|one| one.store.id().to_owned());
        ids.collect()
    }

    /// Tells each provider what a host did with the conversation. An agent calls it in its [`note`](agent_framework_core::Agent::note).
    ///
    /// # Errors
    ///
    /// A provider refuses it.
    pub fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
        self.iter().try_for_each(|one| one.note(session, note))
    }

    /// True without any provider.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The providers for one run. When nobody else keeps the messages, a [`SessionHistory`] goes before all others.
    ///
    /// A history that is only written does not count: the model would forget the conversation.
    #[must_use]
    pub fn for_run(&self, run: ForRun) -> Self {
        let mut providers = self.clone();
        let is_kept = run.continues || run.service_keeps || self.histories().any(|own| own.load);
        if run.has_session && !is_kept {
            // A write-only history can have the same id. When it saves in the session too, this one finds nothing new after it.
            let history = History::new(SessionHistory::new());
            providers.list.insert(0, Arc::new(history));
        }
        providers
    }

    /// These providers with another history in the place of the ones that load messages.
    pub(crate) fn with_run_history(&self, history: History) -> Result<Self> {
        let loads = |one: &Arc<dyn ContextProvider>| one.as_history().is_some_and(|own| own.load);
        let place = self.list.iter().position(loads).unwrap_or_default();
        let mut providers = self.clone().without_loading().list;
        // Nothing before the first one of them went away.
        providers.insert(place, Arc::new(history));
        Self::new(providers)
    }

    /// These providers with the messages of this run as the only history that the model reads. The input has the earlier turns.
    pub(crate) fn with_own_messages(mut self, history: History) -> Self {
        self.list.insert(0, Arc::new(history));
        self.waiting = Arc::default();
        self
    }

    /// These providers without the histories that load messages.
    #[must_use]
    pub(crate) fn without_loading(mut self) -> Self {
        let is_loaded = |one: &Arc<dyn ContextProvider>| one.as_history().is_some_and(|it| it.load);
        self.list.retain(|one| !is_loaded(one));
        self
    }

    /// These providers without the histories in the session. For a turn that waited while the session went back to an older state.
    #[must_use]
    pub(crate) fn without_session(mut self) -> Self {
        let is_there = |one: &Arc<dyn ContextProvider>| {
            let history = one.as_history();
            history.is_some_and(|history| history.store.is_in_session())
        };
        self.list.retain(|one| !is_there(one));
        self
    }

    /// These providers for a run behind a gate where these turns wait.
    #[must_use]
    pub(crate) fn behind(mut self, waiting: Vec<HeldTurn>) -> Self {
        self.waiting = waiting.into();
        self
    }

    pub(crate) fn waiting(&self) -> &[HeldTurn] {
        &self.waiting
    }

    /// The waiting turns whose input a history saves. When they are saved, the session forgets the results of their tools.
    pub(crate) fn waiting_input(&self) -> &[HeldTurn] {
        let is_saved = self.histories().any(|history| history.save_input);
        if is_saved { &self.waiting } else { &[] }
    }

    /// Runs the providers before the first model call. A history adds its messages, and each provider sees what the ones before it
    /// added.
    ///
    /// # Errors
    ///
    /// A provider failed. The later ones do not run, and nothing is saved.
    pub async fn before_run(&self, turn: &mut Turn, mode: SaveMode) -> Result<()> {
        // An agent whose work happens elsewhere has its gate in the values of the turn.
        let outside = waiting_of(turn);
        let waiting = if outside.is_empty() {
            &*self.waiting
        } else {
            &outside
        };
        for provider in self.iter() {
            match provider.as_history() {
                None => provider.before_run(turn).await?,
                Some(history) if history.load && mode != SaveMode::EachCallInService => {
                    let messages = self.load(history, &turn.session, waiting).await?;
                    turn.add_messages(history.store.id(), messages);
                }
                Some(_) => {}
            }
        }
        Ok(())
    }

    /// Shows the complete list of messages to the providers, after [`before_run`](Self::before_run) and before the loop.
    ///
    /// # Errors
    ///
    /// A provider does not allow the run.
    pub fn context_ready(&self, turn: &mut Turn, messages: &MessageList) -> Result<()> {
        let mut providers = self.iter();
        providers.try_for_each(|provider| provider.context_ready(turn, messages))
    }

    /// The messages of all histories that the model gets, each list with its id. The loop reads them again before a later model call,
    /// when each call is saved. The earlier runs that still wait for a check are a part of them.
    ///
    /// # Errors
    ///
    /// A store failed.
    pub async fn load_histories(&self, session: &Session) -> Result<Vec<(Arc<str>, Vec<Message>)>> {
        let mut loaded = Vec::new();
        for history in self.histories().filter(|history| history.load) {
            let messages = self.load(history, session, &self.waiting).await?;
            loaded.push((history.store.id().into(), messages));
        }
        Ok(loaded)
    }

    /// Loads a history for the model, and puts the waiting turns behind it, as it will save them. Questions about approvals that are
    /// answered already do not go to the model.
    async fn load(
        &self,
        history: &History,
        session: &Session,
        waiting: &[HeldTurn],
    ) -> Result<Vec<Message>> {
        let mut messages = history.store.load(session).await?;
        let is_in_session = history.store.is_in_session();
        let is_seen = |turn: &&HeldTurn| !(is_in_session && turn.is_left_out());
        for turn in waiting.iter().filter(is_seen) {
            let part = SavedPart {
                context: turn.context(),
                input: turn.input(),
                answer: &turn.answer(),
            };
            messages.extend(self.messages_for(history, session, part));
        }
        Ok(MessageFilter::apply(
            history.filter_loaded.as_ref(),
            remove_finished_approvals(messages),
        ))
    }

    /// Runs the providers after a good run, in the reverse order. A history saves the messages of the run now, if the loop did not do
    /// it after each call.
    ///
    /// Do not call it for a run that failed: then the history stays as it was, and the caller can send the same input again.
    /// `input_saved` runs one time, when each history that the model reads has saved. Without such a history, it runs when each one that
    /// saves the input has done it. The agent forgets there which tool results were not saved yet. It does not run when a save before it
    /// failed, or when no history saves the input.
    ///
    /// # Errors
    ///
    /// A provider failed. The ones that are left do not run.
    pub async fn after_run(
        &self,
        turn: &FinishedTurn,
        mode: SaveMode,
        end: EndScope,
        input_saved: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<()> {
        for provider in self.iter().rev() {
            let is_due = match end {
                EndScope::Run => true,
                EndScope::Iteration => !provider.once_per_turn(),
                EndScope::Turn => provider.once_per_turn(),
            };
            match provider.as_history() {
                _ if !is_due => {}
                None => provider.after_run(turn).await?,
                Some(history) if mode == SaveMode::AtEnd => {
                    let part = SavedPart {
                        context: &turn.context,
                        input: &turn.input,
                        answer: &turn.answer.messages,
                    };
                    self.save(history, &turn.session, part, input_saved).await?;
                }
                Some(_) => {}
            }
        }
        Ok(())
    }

    /// Tells all providers that the run failed, in the reverse order. Nothing is saved. See
    /// [`ContextProvider::run_failed`].
    pub async fn run_failed(&self, turn: Turn, error: &Error) {
        if self.is_empty() {
            return;
        }
        let turn = turn.finish(AgentResponse::default());
        for provider in self.iter().rev() {
            provider.run_failed(&turn, error).await;
        }
    }

    /// The same as [`after_run`](Self::after_run) for a run that no store has yet, when a middleware can hold the saves back. Behind a
    /// closed gate the providers wait for the decision. Without a yes they never see the answer, and after a change they get only the
    /// changed one.
    ///
    /// # Errors
    ///
    /// A provider failed. The error of one that waited goes to the middleware.
    pub async fn finish(
        &self,
        turn: FinishedTurn,
        end: EndScope,
        gate: Option<&SaveGate>,
    ) -> Result<()> {
        let input_saved = || Ok(());
        let mode = SaveMode::AtEnd;
        let Some(gate) = gate else {
            return self.after_run(&turn, mode, end, &input_saved).await;
        };
        let messages = turn.answer.messages.clone();
        let held = if end == EndScope::Turn {
            HeldAnswer::sum(messages)
        } else {
            HeldAnswer::new(messages)
        };
        let turn = Arc::new(turn);
        let (allowed, providers) = (held.clone(), self.clone());
        let mut saved = Arc::clone(&turn);
        let waiting = HeldTurn::new(turn, Some(held.clone()));
        let left_out = waiting.clone();
        let work = async move {
            let providers = if left_out.is_left_out() {
                providers.without_session()
            } else {
                providers
            };
            if let Some(messages) = allowed.changed() {
                Arc::make_mut(&mut saved).answer.messages = messages;
            }
            providers.after_run(&saved, mode, end, &input_saved).await
        };
        if end == EndScope::Turn {
            // The runs of this turn saved their messages, so here is nothing for a history.
            gate.save_answer(held, work).await
        } else {
            gate.save_turn(waiting, work).await
        }
    }

    /// The list of messages for the loop: first the ones of the providers, then the input. Each message knows where it comes from, so
    /// an old message can never answer a question or start a tool.
    #[must_use]
    pub fn transcript(&self, turn: &Turn) -> Transcript {
        let mut transcript = Transcript::new();
        for (id, messages) in turn.context() {
            let is_history = self.histories().any(|known| known.store.id() == &**id);
            let origin = if is_history {
                Origin::History(Arc::clone(id))
            } else {
                Origin::Context(Arc::clone(id))
            };
            for message in messages {
                transcript.push(message.clone(), origin.clone());
            }
        }
        for message in &turn.input {
            transcript.push(message.clone(), Origin::Input);
        }
        transcript
    }
}

/// Adds the instructions and the tools of the providers to these options.
pub(crate) fn with_additions(options: &ChatOptions, turn: &mut Turn) -> ChatOptions {
    let mut options = options.clone();
    for more in std::mem::take(&mut turn.instructions) {
        options.instructions = Some(match options.instructions.take() {
            Some(known) => known.join(more),
            None => more,
        });
    }
    options.tools.append(&mut turn.tools);
    options
}
