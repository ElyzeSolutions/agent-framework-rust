//! Conditions that are ready to use.

use std::collections::BTreeSet;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Session};

use super::{Decision, LoopCondition, LoopRound};
use crate::mode::Modes;
use crate::texts::fill;
use crate::todo::TodoItem;
use crate::{ModeProvider, TodoProvider};

/// Goes on until the answer has a word that the agent writes when it is done.
///
/// ```
/// use agent_framework_harness::looping::{AgentLoop, CompletionMarker};
///
/// let agent_loop = AgentLoop::new(CompletionMarker::new("<done>"));
/// ```
#[derive(Debug, Clone)]
pub struct CompletionMarker {
    marker: String,
    text: String,
}

impl CompletionMarker {
    /// Waits for this word. A loop refuses one that is empty, because each answer would have it.
    #[must_use]
    pub fn new(marker: impl Into<String>) -> Self {
        Self {
            marker: marker.into(),
            text: "Continue working on the request. When you have fully completed the task, end your response with the marker \
                   '{completion_marker}' to indicate completion."
                .to_owned(),
        }
    }

    /// Sets the input of the next round. `{completion_marker}` becomes the word, and `{last_response}` the text of the last answer.
    #[must_use]
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }
}

impl LoopCondition for CompletionMarker {
    fn decide<'a>(&'a self, round: &'a LoopRound) -> BoxFuture<'a, Result<Decision>> {
        let answer = round.answer.text();
        let decision = if answer.contains(&self.marker) {
            Decision::stop()
        } else {
            let values = [
                ("completion_marker", self.marker.as_str()),
                ("last_response", answer.as_str()),
            ];
            remind(fill(&self.text, &values))
        };
        Box::pin(std::future::ready(Ok(decision)))
    }

    fn check(&self) -> Result<()> {
        if self.marker.trim().is_empty() {
            let text = "The word that ends a loop must not be empty.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(())
    }
}

/// Goes on while the todo list of the session has open items. The agent reads which ones.
///
/// Without a session there is no list that lasts, so there is no second round.
///
/// ```
/// use agent_framework_harness::looping::{AgentLoop, TodosRemaining};
/// use agent_framework_harness::{ModeProvider, TodoProvider};
///
/// # fn main() -> agent_framework_core::types::Result<()> {
/// let (todos, modes) = (TodoProvider::new(), ModeProvider::new());
/// // The agent and the loop need the same providers.
/// let agent_loop = AgentLoop::new(TodosRemaining::new(&todos).in_modes(&modes, ["execute"])?);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct TodosRemaining {
    todos: TodoProvider,
    modes: Option<(Modes, BTreeSet<String>)>,
    text: String,
}

impl TodosRemaining {
    /// Looks at the list of this provider.
    #[must_use]
    pub fn new(todos: &TodoProvider) -> Self {
        Self {
            todos: todos.clone(),
            modes: None,
            text: "You still have {remaining_todo_count} open todo item(s) that must be addressed before you can finish:\n\
                   {remaining_todos}\n\nContinue working through them now. Mark each todo complete as you finish it, and only stop once \
                   every todo item is complete."
                .to_owned(),
        }
    }

    /// Goes on only in these modes. In the other ones the agent talks with the person after each run, for example to make a plan.
    ///
    /// # Errors
    ///
    /// There is no mode, or the provider does not have it. Then the loop could never go on.
    pub fn in_modes<M: AsRef<str>>(
        mut self,
        provider: &ModeProvider,
        modes: impl IntoIterator<Item = M>,
    ) -> Result<Self> {
        let modes: BTreeSet<String> = modes
            .into_iter()
            .map(|mode| mode.as_ref().trim().to_lowercase())
            .collect();
        let refuse = |text| Err(Error::new(ErrorKind::InvalidValue, text));
        if modes.is_empty() {
            return refuse("A loop for some modes needs at least one mode.".to_owned());
        }
        let known = provider.modes();
        if let Some(mode) = modes
            .iter()
            .find(|mode| !known.names().any(|name| name == mode.as_str()))
        {
            return refuse(format!(
                "The loop is for the mode '{mode}', and the agent does not have it."
            ));
        }
        self.modes = Some((known.clone(), modes));
        Ok(self)
    }

    /// Sets the input of the next round. `{remaining_todos}` becomes the list, and `{remaining_todo_count}` the number.
    #[must_use]
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    /// The open items, when the loop is for the mode of the session.
    async fn open_items(&self, session: &Session) -> Result<Vec<TodoItem>> {
        if let Some((modes, looping)) = &self.modes
            && !looping.contains(&modes.current(session)?)
        {
            return Ok(Vec::new());
        }
        self.todos.open_items(session).await
    }
}

impl LoopCondition for TodosRemaining {
    fn decide<'a>(&'a self, round: &'a LoopRound) -> BoxFuture<'a, Result<Decision>> {
        Box::pin(async move {
            let Some(session) = &round.session else {
                return Ok(Decision::stop());
            };
            let open = self.open_items(session).await?;
            if open.is_empty() {
                return Ok(Decision::stop());
            }
            let lines: Vec<_> = open
                .iter()
                .map(|item| format!("- {}", item.title))
                .collect();
            let values = [
                ("remaining_todo_count", open.len().to_string()),
                ("remaining_todos", lines.join("\n")),
            ];
            Ok(remind(fill(&self.text, &values)))
        })
    }
}

/// Another round with this input.
fn remind(text: String) -> Decision {
    Decision::go_on()
        .with_feedback(text.clone())
        .with_input(text)
}
