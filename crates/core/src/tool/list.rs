//! Lists of tools.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_types::{Error, ErrorKind, Result};

use super::Tool;

/// Adds the tools of `more` to `list`. The same tool two times is one tool.
///
/// # Errors
///
/// Two different tools have the same name. Then `list` does not change.
pub fn join_tools(list: &mut Vec<Tool>, more: &[Tool]) -> Result<()> {
    let start = list.len();
    for tool in more {
        let name = tool.name();
        let is_known = list.iter().any(|known| known.is_same(tool));
        if !is_known && !name.is_empty() && list.iter().any(|known| known.name() == name) {
            list.truncate(start);
            let text = format!("Duplicate tool name '{name}'. Tool names must be unique.");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        if !is_known {
            list.push(tool.clone());
        }
    }
    Ok(())
}

/// The tools of one run. A tool can add and remove tools: the model sees the change with its next call. The list of the caller and
/// other runs do not change.
#[derive(Debug, Clone, Default)]
pub struct LiveTools(Arc<Mutex<Vec<Tool>>>);

impl LiveTools {
    /// Starts with these tools.
    #[must_use]
    pub fn new(tools: Vec<Tool>) -> Self {
        Self(Arc::new(Mutex::new(tools)))
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Tool>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The tools now.
    #[must_use]
    pub fn snapshot(&self) -> Vec<Tool> {
        self.lock().clone()
    }

    /// Adds all tools, or none. New tools go to the end, so the prompt cache of the service stays valid.
    ///
    /// # Errors
    ///
    /// Another tool has one of the names.
    pub fn add(&self, tools: &[Tool]) -> Result<()> {
        join_tools(&mut self.lock(), tools)
    }

    /// Removes the tools with these names. A name that nobody has does nothing.
    pub fn remove(&self, names: &[&str]) {
        self.lock().retain(|tool| !names.contains(&tool.name()));
    }
}
