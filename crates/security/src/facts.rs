//! What the parts of this crate tell each other about one call. Each value is a Rust value, so no JSON can make one.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_core::{ChatClient, ToolContext, ToolError};

use crate::{Label, Scope, combine};

/// The labels of one call, for a log or an own middleware. The tracker puts it into the metadata of the call. The policy does not
/// read it there, so a change does nothing.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct CallLabels {
    /// The conversation before the call.
    pub context: Label,
    /// The arguments with all contents behind their references.
    pub arguments: Label,
    /// The result. `None`: the call has no result yet.
    pub result: Option<Label>,
}

impl CallLabels {
    /// The conversation and the arguments together. The model saw the conversation when it wrote the arguments.
    #[must_use]
    pub fn effective(&self) -> Label {
        combine([&self.context, &self.arguments])
    }
}

/// Labels that a tool of the framework gives its own contents.
///
/// A tracker takes such a label as it is, but never looser than the arguments of the call. It is found by the content: when a
/// middleware changes the content, the label is gone, and the content counts as one of a stranger.
#[derive(Clone, Default)]
pub struct ResultLabels(Arc<Mutex<Vec<(Content, Known)>>>);

/// What the framework knows about a content.
#[derive(Clone)]
pub(crate) struct Known {
    pub(crate) label: Label,
    pub(crate) origin: Origin,
}

/// Where a known content comes from.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Origin {
    /// The framework wrote the text itself, without a part of the arguments.
    Framework,
    /// The model asked to see it, so nobody hides it.
    Shown,
    /// A tool of the program.
    Tool,
}

impl fmt::Debug for ResultLabels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ResultLabels")
    }
}

impl ResultLabels {
    /// Gives a content its label. The program answers for each label, so never take it from a text or a server.
    pub fn set(&self, content: &Content, label: Label) {
        self.put(content, label, Origin::Tool);
    }

    /// The same for a content that the model must see.
    pub(crate) fn expose(&self, content: &Content, label: Label) {
        self.put(content, label, Origin::Shown);
    }

    /// Says that the framework wrote this text. It is trusted and public.
    pub(crate) fn own(&self, content: &Content) {
        self.put(content, Label::default(), Origin::Framework);
    }

    fn put(&self, content: &Content, label: Label, origin: Origin) {
        let mut labels = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        labels.push((content.clone(), Known { label, origin }));
    }

    /// The label of a content. Two equal contents with two labels have both.
    pub(crate) fn of(&self, content: &Content) -> Option<Known> {
        let labels = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let own = labels.iter().filter(|(known, _)| known == content);
        let own: Vec<&Known> = own.map(|(_, known)| known).collect();
        let origin = own.iter().map(|known| known.origin).max()?;
        Some(Known {
            label: combine(own.iter().map(|known| &known.label)),
            origin,
        })
    }
}

/// The security state for a tool while its call runs. It is in the values of the context.
#[derive(Clone)]
pub struct Security {
    /// The state of the session.
    pub scope: Scope,
    /// Labels for the contents of the tool.
    pub labels: ResultLabels,
    pub(crate) quarantine: Option<Arc<dyn ChatClient>>,
}

impl fmt::Debug for Security {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Security")
            .field("scope", &self.scope)
            .field("has_quarantine", &self.quarantine.is_some())
            .finish_non_exhaustive()
    }
}

impl Security {
    /// The state for a tool. `None`: no tracker is around the call.
    #[must_use]
    pub fn of(context: &ToolContext) -> Option<&Self> {
        context.values.get()
    }
}

/// Turns an error into the end of a call. When the security state cannot be read, the whole run stops: nobody knows what the model saw.
pub(crate) fn end_of(error: Error) -> ToolError {
    match error.kind() {
        ErrorKind::Storage | ErrorKind::MiddlewareFailure => ToolError::Abort(error),
        _ => ToolError::Failed(error),
    }
}

/// The run must stop, because it is not safe to go on.
pub(crate) fn unsafe_run(text: impl Into<String>) -> ToolError {
    ToolError::Abort(Error::new(ErrorKind::MiddlewareFailure, text))
}
