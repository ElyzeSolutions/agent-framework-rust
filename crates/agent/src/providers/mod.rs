//! The context providers of an agent, and the order in which they work.

mod filtered;
mod save;

use std::sync::Arc;

use agent_framework_core::transcript::{MessageList, Origin, Transcript};
use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message, Result};
use agent_framework_core::{
    ChatOptions, ContextProvider, FinishedTurn, History, MessageFilter, Session, StateId, Turn,
    keys,
};
use agent_framework_engine::{HeldAnswer, SaveGate};

pub use filtered::FilteredProvider;
pub use save::SavedPart;

use crate::{SessionHistory, remove_finished_approvals};

/// Who saves the history of a run, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HistoryMode {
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
pub enum RunEnd {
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
pub struct Providers(Vec<Arc<dyn ContextProvider>>);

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
        Ok(Self(providers))
    }

    /// The providers in order.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Arc<dyn ContextProvider>> {
        self.0.iter()
    }

    /// The histories in order.
    pub fn histories(&self) -> impl DoubleEndedIterator<Item = &History> {
        self.0.iter().filter_map(ContextProvider::as_history)
    }

    /// The memories of the agents that the providers can start, see [`Agent::state_ids`](agent_framework_core::Agent::state_ids).
    #[must_use]
    pub fn state_ids(&self) -> Vec<StateId> {
        self.0.iter().flat_map(ContextProvider::state_ids).collect()
    }

    /// True without any provider.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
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
            providers.0.insert(0, Arc::new(history));
        }
        providers
    }

    /// These providers with another history in the place of the ones that load messages.
    pub(crate) fn with_run_history(&self, history: History) -> Result<Self> {
        let loads = |one: &Arc<dyn ContextProvider>| one.as_history().is_some_and(|own| own.load);
        let place = self.0.iter().position(loads).unwrap_or_default();
        let mut providers = self.clone().without_loading().0;
        // Nothing before the first one of them went away.
        providers.insert(place, Arc::new(history));
        Self::new(providers)
    }

    /// These providers without the histories that load messages.
    #[must_use]
    pub(crate) fn without_loading(self) -> Self {
        let mut providers = self.0;
        providers.retain(|one| one.as_history().is_none_or(|history| !history.load));
        Self(providers)
    }

    /// Runs the providers before the first model call. A history adds its messages, and each provider sees what the ones before it
    /// added.
    ///
    /// # Errors
    ///
    /// A provider failed. The later ones do not run, and nothing is saved.
    pub async fn before_run(&self, turn: &mut Turn, mode: HistoryMode) -> Result<()> {
        for provider in self.iter() {
            match provider.as_history() {
                None => provider.before_run(turn).await?,
                Some(history) if history.load && mode != HistoryMode::EachCallInService => {
                    let messages = load(history, &turn.session).await?;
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
    /// when each call is saved.
    ///
    /// # Errors
    ///
    /// A store failed.
    pub async fn load_histories(&self, session: &Session) -> Result<Vec<(Arc<str>, Vec<Message>)>> {
        let mut loaded = Vec::new();
        for history in self.histories().filter(|history| history.load) {
            loaded.push((history.store.id().into(), load(history, session).await?));
        }
        Ok(loaded)
    }

    /// Runs the providers after a good run, in the reverse order. A history saves the messages of the run now, if the loop did not do
    /// it after each call.
    ///
    /// Do not call it for a run that failed: then the history stays as it was, and the caller can send the same input again.
    /// `input_saved` runs each time after a history saved the input. The agent forgets there which tool results were not saved yet.
    ///
    /// # Errors
    ///
    /// A provider failed. The ones that are left do not run.
    pub async fn after_run(
        &self,
        turn: &FinishedTurn,
        mode: HistoryMode,
        end: RunEnd,
        input_saved: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<()> {
        for provider in self.iter().rev() {
            let is_due = match end {
                RunEnd::Run => true,
                RunEnd::Iteration => !provider.once_per_turn(),
                RunEnd::Turn => provider.once_per_turn(),
            };
            match provider.as_history() {
                _ if !is_due => {}
                None => provider.after_run(turn).await?,
                Some(history) if mode == HistoryMode::AtEnd => {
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
        mut turn: FinishedTurn,
        end: RunEnd,
        gate: Option<&SaveGate>,
    ) -> Result<()> {
        let input_saved = || Ok(());
        let mode = HistoryMode::AtEnd;
        let Some(gate) = gate else {
            return self.after_run(&turn, mode, end, &input_saved).await;
        };
        let messages = turn.answer.messages.clone();
        let held = if end == RunEnd::Turn {
            HeldAnswer::sum(messages)
        } else {
            HeldAnswer::new(messages)
        };
        let (allowed, providers) = (held.clone(), self.clone());
        let work = async move {
            if let Some(messages) = allowed.changed() {
                turn.answer.messages = messages;
            }
            providers.after_run(&turn, mode, end, &input_saved).await
        };
        gate.save_answer(held, work).await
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

/// Loads a history for the model. Questions about approvals that are answered already do not go to it.
async fn load(history: &History, session: &Session) -> Result<Vec<Message>> {
    let messages = remove_finished_approvals(history.store.load(session).await?);
    Ok(MessageFilter::apply(
        history.filter_loaded.as_ref(),
        messages,
    ))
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
