//! Tells the model in which mode it is.

use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Json, Session, Tool, ToolError, Turn};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::modes::invalid;
use super::{Modes, Notice, texts};
use crate::tools::{NoInput, object, tool};

/// Lets the model work in modes, for example first `plan` and then `execute`.
///
/// It adds the tools `mode_set` and `mode_get`, and instructions for the modes. When the program changes the mode with
/// [`Modes::change`], the next run starts with a message about it.
///
/// ```
/// use agent_framework_harness::ModeProvider;
///
/// # fn main() -> agent_framework_core::types::Result<()> {
/// let usual = ModeProvider::new();
/// let own = ModeProvider::with_modes([("Draft", "Write fast."), ("Final", "Check each word.")])?;
/// assert_eq!(own.modes().default_mode(), "draft");
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct ModeProvider {
    modes: Modes,
    /// What to do in each mode, in the order of the modes. Without a value the provider has its usual modes.
    texts: Option<Arc<[String]>>,
    instructions: Option<Arc<str>>,
    has_set: bool,
    has_get: bool,
}

impl Default for ModeProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ModeProvider {
    /// The usual id of the provider.
    pub const ID: &'static str = "agent_mode";

    /// The modes `plan` and `execute`, with the usual texts.
    #[must_use]
    pub fn new() -> Self {
        Self {
            modes: Modes::default(),
            texts: None,
            instructions: None,
            has_set: true,
            has_get: true,
        }
    }

    /// Modes of the program: the name of each one, and what to do in it. A new session starts with the first one.
    ///
    /// # Errors
    ///
    /// There is no mode, or a name comes twice.
    pub fn with_modes<N: AsRef<str>, T: Into<String>>(
        modes: impl IntoIterator<Item = (N, T)>,
    ) -> Result<Self> {
        let modes = modes.into_iter().map(|(name, text)| (name, text.into()));
        let (names, texts): (Vec<N>, Vec<String>) = modes.unzip();
        if names.is_empty() {
            return Err(invalid("mode_instructions must contain at least one mode."));
        }
        Ok(Self {
            modes: Modes::new(names)?,
            texts: Some(texts.into()),
            ..Self::new()
        })
    }

    /// Sets the mode of a new session.
    ///
    /// # Errors
    ///
    /// There is no such mode.
    pub fn with_default(mut self, mode: &str) -> Result<Self> {
        self.modes = self.modes.with_default(mode)?;
        Ok(self)
    }

    /// Sets the id. The mode is kept under it.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.modes = self.modes.with_id(id);
        self
    }

    /// Sets the instructions. `{available_modes}` becomes the list of the modes, and `{current_mode}` the mode of the session. An
    /// empty text keeps the usual instructions.
    #[must_use]
    pub fn with_instructions(mut self, instructions: &str) -> Self {
        self.instructions = (!instructions.is_empty()).then(|| instructions.into());
        self
    }

    /// The model gets no tool `mode_set`: the program changes the mode. The usual texts say so, and texts of the program stay.
    #[must_use]
    pub fn without_mode_set(mut self) -> Self {
        self.has_set = false;
        self
    }

    /// The model gets no tool `mode_get`. The usual instructions still name the mode.
    #[must_use]
    pub fn without_mode_get(mut self) -> Self {
        self.has_get = false;
        self
    }

    /// The modes. With them the program reads and changes the mode of a session as the provider does.
    #[must_use]
    pub fn modes(&self) -> &Modes {
        &self.modes
    }

    /// The instructions for a session in this mode.
    #[must_use]
    pub fn instructions(&self, mode: &str) -> String {
        let plan = if self.has_set {
            texts::PLAN.to_owned()
        } else {
            texts::PLAN.replace(texts::PLAN_END, texts::PLAN_END_HIDDEN)
        };
        let usual = [plan, texts::EXECUTE.to_owned()];
        let texts = self.texts.as_deref().unwrap_or(&usual);
        let mut list = String::new();
        for (name, text) in self.modes.names().zip(texts) {
            let part = ["#### ", self.modes.shown(name), "\n\n", text, "\n\n"];
            list.extend(part);
        }
        let instructions = match &self.instructions {
            Some(own) => own.to_string(),
            None => self.usual_instructions(),
        };
        let with_list = instructions.replace("{available_modes}", &list);
        with_list.replace("{current_mode}", mode)
    }

    fn usual_instructions(&self) -> String {
        let mut text = texts::INSTRUCTIONS.to_owned();
        if !self.has_get {
            text = text.replace(texts::GET, "");
        }
        if !self.has_set {
            text = text.replace(texts::SET, texts::SET_HIDDEN);
        }
        text
    }
}

impl ContextProvider for ModeProvider {
    fn id(&self) -> &str {
        self.modes.id()
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::AGENT_MODE_PROVIDER);
        Box::pin(async move {
            let (mode, previous) = self.modes.begin_run(&turn.session)?;
            turn.add_instructions(self.instructions(&mode));
            let current = Current {
                modes: self.modes.clone(),
                session: turn.session.clone(),
            };
            if self.has_set {
                turn.add_tool(current.set_tool());
            }
            if self.has_get {
                turn.add_tool(current.get_tool());
            }
            if let Some(previous) = previous {
                let (from, to) = (self.modes.shown(&previous), self.modes.shown(&mode));
                let text = format!(
                    "[Mode changed: The operating mode has been switched from \"{from}\" to \"{to}\". You must now adjust \
                     your behavior to match the \"{to}\" mode.]"
                );
                turn.add_messages(self.id(), [Message::user(text)]);
            }
            Ok(())
        })
    }
}

/// The mode of one session.
#[derive(Clone)]
struct Current {
    modes: Modes,
    session: Session,
}

/// The input of `mode_set`.
#[derive(Deserialize)]
struct Set {
    mode: String,
}

/// The answer of both tools.
#[derive(Serialize)]
struct Answer {
    mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

impl Current {
    fn set_tool(&self) -> Tool {
        let schema = object(&json!({"mode": {"type": "string"}}), &["mode"]);
        let run = |this: Self, input: Set| async move {
            let mode = this
                .modes
                .change(&this.session, &input.mode, Notice::None)?;
            let message = Some(format!("Mode changed to '{mode}'."));
            Ok::<_, ToolError>(Json(Answer { mode, message }))
        };
        let description = "Switch the agent's operating mode.";
        tool(self, "mode_set", description, schema, run)
    }

    fn get_tool(&self) -> Tool {
        let run = |this: Self, _: NoInput| async move {
            let mode = this.modes.current(&this.session)?;
            let message = None;
            Ok::<_, ToolError>(Json(Answer { mode, message }))
        };
        let description = "Get the agent's current operating mode.";
        tool(self, "mode_get", description, object(&json!({}), &[]), run)
    }
}
