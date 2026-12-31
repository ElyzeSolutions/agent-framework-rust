//! Which messages a context provider sees.

use std::sync::Arc;

use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{
    BoxFuture, ContextProvider, FinishedTurn, HostNote, Session, StateId, Turn, share,
};

type Before = Box<dyn Fn(&Turn) -> Vec<Message> + Send + Sync>;
type After = Box<dyn Fn(&FinishedTurn) -> Vec<Message> + Send + Sync>;

/// A context provider that sees other messages than the ones of the caller and of the run.
///
/// A provider sees the new messages of the caller as its input. For a memory, for example, this can be too little or too much. The
/// functions here give it another list. They can also take the messages of the history and of other providers, which are in
/// [`Turn::context`] and [`FinishedTurn::context`]. Only this provider sees the list: the model gets the same messages as before.
///
/// ```
/// # use agent_framework_agent::FilteredProvider;
/// # use agent_framework_core::{ContextProvider, types::{Result, Role}};
/// # fn quiet(memory: impl ContextProvider + 'static) -> Result<FilteredProvider> {
/// // The memory learns nothing from the results of tools.
/// Ok(FilteredProvider::new(memory)?.saved_answer(|turn| {
///     let messages = turn.answer.messages.iter();
///     messages.filter(|one| one.role != Role::TOOL).cloned().collect()
/// }))
/// # }
/// ```
pub struct FilteredProvider {
    next: Arc<dyn ContextProvider>,
    input: Option<Before>,
    saved_input: Option<After>,
    saved_answer: Option<After>,
}

impl FilteredProvider {
    /// Puts filters around a provider. Without a filter nothing changes.
    ///
    /// # Errors
    ///
    /// The provider is a history. The agent loads and saves it itself, and it has filters of its own, such as
    /// [`History::filter_input`](agent_framework_core::History::filter_input).
    pub fn new(provider: impl ContextProvider + 'static) -> Result<Self> {
        if provider.as_history().is_some() {
            let text = format!(
                "The history '{}' has filters of its own. Set them there.",
                provider.id()
            );
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(Self {
            next: share(provider, |it| it),
            input: None,
            saved_input: None,
            saved_answer: None,
        })
    }

    /// The input that the provider sees before the run.
    #[must_use]
    pub fn input(mut self, choose: impl Fn(&Turn) -> Vec<Message> + Send + Sync + 'static) -> Self {
        self.input = Some(Box::new(choose));
        self
    }

    /// The input that the provider sees after the run.
    #[must_use]
    pub fn saved_input(
        mut self,
        choose: impl Fn(&FinishedTurn) -> Vec<Message> + Send + Sync + 'static,
    ) -> Self {
        self.saved_input = Some(Box::new(choose));
        self
    }

    /// The messages of the answer that the provider sees after the run.
    #[must_use]
    pub fn saved_answer(
        mut self,
        choose: impl Fn(&FinishedTurn) -> Vec<Message> + Send + Sync + 'static,
    ) -> Self {
        self.saved_answer = Some(Box::new(choose));
        self
    }
}

impl ContextProvider for FilteredProvider {
    fn id(&self) -> &str {
        self.next.id()
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let Some(choose) = &self.input else {
            return self.next.before_run(turn);
        };
        Box::pin(async move {
            let seen = choose(turn);
            let input = std::mem::replace(&mut turn.input, seen);
            let done = self.next.before_run(turn).await;
            turn.input = input;
            done
        })
    }

    fn context_ready(&self, turn: &mut Turn, messages: &MessageList) -> Result<()> {
        self.next.context_ready(turn, messages)
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        if self.saved_input.is_none() && self.saved_answer.is_none() {
            return self.next.after_run(turn);
        }
        Box::pin(async move {
            let mut seen = turn.clone();
            if let Some(choose) = &self.saved_input {
                seen.input = choose(turn);
            }
            if let Some(choose) = &self.saved_answer {
                seen.answer.messages = choose(turn);
            }
            self.next.after_run(&seen).await
        })
    }

    /// It sees the same input as after a good run.
    fn run_failed<'a>(&'a self, turn: &'a FinishedTurn, error: &'a Error) -> BoxFuture<'a, ()> {
        let Some(choose) = &self.saved_input else {
            return self.next.run_failed(turn, error);
        };
        Box::pin(async move {
            let mut seen = turn.clone();
            seen.input = choose(turn);
            self.next.run_failed(&seen, error).await;
        })
    }

    fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
        self.next.note(session, note)
    }

    fn once_per_turn(&self) -> bool {
        self.next.once_per_turn()
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.next.state_ids()
    }
}
