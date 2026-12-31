//! Which tools of a request the model may use.

use std::collections::HashSet;

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};

use super::{ChatOptions, ToolChoice, ToolMode};
use crate::{Tool, ToolRunner};

/// Where a service has the name of a tool one level deeper.
const INNER: [&str; 4] = ["function", "custom", "toolSpec", "systemTool"];

/// The tools that the list of a [`ToolChoice`] allows, for a client whose service has no field for such a list. The
/// client sends only these.
///
/// A tool that the service runs often has no name of its own. Its name is then the label of its server or its type, for example
/// `web_search`.
#[derive(Debug, Clone, Default)]
pub struct AllowedTools<'a> {
    /// `None`: all tools.
    names: Option<HashSet<&'a str>>,
    is_required: bool,
}

impl ChatOptions {
    /// The tools that the model may use.
    #[must_use]
    pub fn allowed_tools(&self) -> AllowedTools<'_> {
        AllowedTools::new(self.tool_choice.as_ref())
    }
}

impl<'a> AllowedTools<'a> {
    /// The tools that this choice allows. No choice allows all.
    #[must_use]
    pub fn new(choice: Option<&'a ToolChoice>) -> Self {
        let names = choice.and_then(ToolChoice::allowed);
        Self {
            names: names.map(|names| names.iter().map(String::as_str).collect()),
            is_required: choice.is_some_and(|choice| choice.mode() == ToolMode::Required),
        }
    }

    /// True when there is a list. Without one, all tools are allowed.
    #[must_use]
    pub fn is_limited(&self) -> bool {
        self.names.is_some()
    }

    /// The name of a tool in a list.
    #[must_use]
    pub fn name_of(tool: &Tool) -> Option<&str> {
        match tool.runner() {
            ToolRunner::Service(json) if tool.name().is_empty() => name_of(json),
            _ => Some(tool.name()),
        }
    }

    /// True for a tool that the model may use.
    #[must_use]
    pub fn has(&self, tool: &Tool) -> bool {
        self.names.is_none() || Self::name_of(tool).is_some_and(|name| self.has_name(name))
    }

    /// The same for a tool in the form of a service.
    #[must_use]
    pub fn has_json(&self, tool: &JsonMap) -> bool {
        self.names.is_none() || name_of(tool).is_some_and(|name| self.has_name(name))
    }

    fn has_name(&self, name: &str) -> bool {
        self.names.as_ref().is_none_or(|names| names.contains(name))
    }

    /// Checks what is left. `is_empty` says that the service gets no tool.
    ///
    /// # Errors
    ///
    /// The model must call a tool, and the list leaves none.
    pub fn check(&self, is_empty: bool) -> Result<()> {
        if is_empty && self.is_required && self.is_limited() {
            let text = "tool_choice 'required' needs a tool, and 'allowed_tools' names none of the tools of the request";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(())
    }
}

/// The name of a tool in the form of a service: its own one, or the one inside of it, or what else tells it from the others.
fn name_of(tool: &JsonMap) -> Option<&str> {
    fn text<'a>(map: &'a JsonMap, key: &str) -> Option<&'a str> {
        let text = map.get(key)?.as_str()?;
        Some(text).filter(|text| !text.is_empty())
    }
    let inner = || {
        let mut keys = INNER.iter();
        keys.find_map(|key| text(tool.get(*key)?.as_object()?, "name"))
    };
    text(tool, "name")
        .or_else(inner)
        .or_else(|| text(tool, "server_label"))
        .or_else(|| text(tool, "type"))
        .or_else(|| match tool.len() {
            // Google names a tool with the only key of the object.
            1 => tool.keys().next().map(String::as_str),
            _ => None,
        })
}
