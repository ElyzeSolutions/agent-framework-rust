//! Facts about a tool for the program and for the client. The loop does not read them.

use super::Tool;

/// Tools that belong together, for example all reads of one service. A client can show them to the model as one name.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ToolGroup {
    /// The name of the group.
    pub name: String,
    /// What the tools of the group are for.
    pub description: String,
}

impl ToolGroup {
    /// A group. All its tools have the same name and description of the group.
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
        }
    }
}

/// When the model sees a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ToolVisibility {
    /// In each request.
    #[default]
    Always,
    /// When it searches for the tool, if its service has such a search. Without one, in each request.
    Deferred,
}

/// What a tool does to the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ToolEffect {
    /// Nobody said it. Treat the tool as one that changes something.
    #[default]
    Unknown,
    /// It only reads.
    ReadOnly,
    /// It changes something.
    Changes,
}

impl Tool {
    /// Puts the tool into a group.
    #[must_use]
    pub fn with_group(self, group: ToolGroup) -> Self {
        self.change(|spec| spec.group = Some(group))
    }

    /// The model sees the tool only when it searches for it.
    #[must_use]
    pub fn deferred(self) -> Self {
        self.change(|spec| spec.visibility = ToolVisibility::Deferred)
    }

    /// Says what the tool does to the world.
    #[must_use]
    pub fn with_effect(self, effect: ToolEffect) -> Self {
        self.change(|spec| spec.effect = effect)
    }

    /// Sets the most tokens of one result for the model.
    #[must_use]
    pub fn with_result_limit(self, tokens: std::num::NonZeroU32) -> Self {
        self.change(|spec| spec.result_limit = Some(tokens))
    }
}
