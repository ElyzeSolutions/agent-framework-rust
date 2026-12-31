//! What is known about a content: can somebody outside have written it, and who may read it.

use std::fmt;

use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};

use crate::{PRINCIPALS, Principals};

/// Who can have written a content.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Integrity {
    /// The program or the person who asks.
    #[default]
    Trusted,
    /// Anybody. The content can have instructions for the model.
    Untrusted,
}

/// Who may read a content.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Confidentiality {
    /// Everybody.
    #[default]
    Public,
    /// Not everybody.
    Private,
    /// Only the persons in [`Label::principals`].
    UserIdentity,
}

impl Integrity {
    /// The name in JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Untrusted => "untrusted",
        }
    }
}

impl Confidentiality {
    /// The name in JSON.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
            Self::UserIdentity => "user_identity",
        }
    }
}

/// The label of a content.
///
/// The JSON form needs both parts. A label that has only one of them is an error, because nobody knows the other one.
#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Label {
    /// Who can have written it.
    pub integrity: Integrity,
    /// Who may read it.
    pub confidentiality: Confidentiality,
    /// Notes, and the persons under [`PRINCIPALS`]. A note can be a text of a stranger: do not show it to the model.
    #[serde(default, skip_serializing_if = "JsonMap::is_empty")]
    pub metadata: JsonMap,
}

/// The notes can be private, so only their number is shown.
impl fmt::Debug for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Label")
            .field("integrity", &self.integrity)
            .field("confidentiality", &self.confidentiality)
            .field("notes", &self.metadata.len())
            .finish()
    }
}

impl Label {
    /// A label without notes.
    #[must_use]
    pub fn new(integrity: Integrity, confidentiality: Confidentiality) -> Self {
        Self {
            integrity,
            confidentiality,
            metadata: JsonMap::new(),
        }
    }

    /// Untrusted and public: a text from outside.
    #[must_use]
    pub fn untrusted() -> Self {
        Self::new(Integrity::Untrusted, Confidentiality::Public)
    }

    /// The strictest label: untrusted, and nobody may read it. It is for contents that cannot be examined.
    #[must_use]
    pub fn strictest() -> Self {
        Self::new(Integrity::Untrusted, Confidentiality::UserIdentity)
    }

    /// Only these persons may read the content.
    #[must_use]
    pub fn only_for(mut self, principals: &Principals) -> Self {
        self.confidentiality = Confidentiality::UserIdentity;
        self.metadata
            .insert(PRINCIPALS.to_owned(), principals.to_value());
        self
    }

    /// Sets the notes.
    #[must_use]
    pub fn with_metadata(mut self, metadata: JsonMap) -> Self {
        self.metadata = metadata;
        self
    }

    /// The label without its notes, as the model may see it.
    #[must_use]
    pub fn without_metadata(&self) -> Self {
        Self::new(self.integrity, self.confidentiality)
    }

    /// The label with its persons and without its other notes. The notes can be a text of a stranger.
    pub(crate) fn only_facts(&self) -> Self {
        let mut facts = self.without_metadata();
        if let Some(principals) = self.metadata.get(PRINCIPALS) {
            facts
                .metadata
                .insert(PRINCIPALS.to_owned(), principals.clone());
        }
        facts
    }

    /// True when only the program or the person who asks can have written it.
    #[must_use]
    pub fn is_trusted(&self) -> bool {
        self.integrity == Integrity::Trusted
    }

    /// True when everybody may read it.
    #[must_use]
    pub fn is_public(&self) -> bool {
        self.confidentiality == Confidentiality::Public
    }

    /// The persons that may read it. `None`: the label names nobody, or its list is wrong.
    #[must_use]
    pub fn principals(&self) -> Option<Principals> {
        Principals::read(self.metadata.get(PRINCIPALS)?).ok()
    }

    /// True when a content with this label may go to a place that accepts at most `limit`. A content for certain persons needs a
    /// place for at least these persons.
    #[must_use]
    pub fn may_go_to(&self, limit: Confidentiality, readers: Option<&Principals>) -> bool {
        if self.confidentiality > limit {
            return false;
        }
        if self.confidentiality != Confidentiality::UserIdentity {
            return true;
        }
        let own = self.principals();
        own.zip(readers)
            .is_some_and(|(own, readers)| own.is_part_of(readers))
    }
}

/// Joins labels: the strictest part of each one counts.
///
/// The persons are united. When a label for certain persons does not name them, the result names nobody, so nobody gets the content.
pub fn combine<'a>(labels: impl IntoIterator<Item = &'a Label>) -> Label {
    let mut joined = Label::default();
    let mut persons: Option<Principals> = None;
    let mut all_known = true;
    for label in labels {
        joined.integrity = joined.integrity.max(label.integrity);
        joined.confidentiality = joined.confidentiality.max(label.confidentiality);
        let notes = label.metadata.iter();
        let notes = notes.filter(|(name, _)| *name != PRINCIPALS);
        let notes = notes.map(|(name, note)| (name.clone(), note.clone()));
        joined.metadata.extend(notes);
        if label.confidentiality != Confidentiality::UserIdentity {
            continue;
        }
        match (label.principals(), &mut persons) {
            (None, _) => all_known = false,
            (Some(more), Some(known)) => known.join(more),
            (Some(more), None) => persons = Some(more),
        }
    }
    match persons {
        Some(persons) if all_known => joined.only_for(&persons),
        _ => joined,
    }
}
