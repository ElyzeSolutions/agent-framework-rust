//! What the cutter gives, and what it can be told.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// The kind of a block. The start of the block decides it, and later text never changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Kind {
    /// A line that starts with one to six `#`.
    Heading,
    /// A line across the page.
    Rule,
    /// Code in a fence, or code with four spaces before each line. It grows by complete lines.
    Code,
    /// A fence with a registered name. Its text comes in one piece, when the fence is closed.
    Whole,
    /// A table. It grows by complete rows.
    Table,
    /// A list with all that is inside its items. It grows by items.
    List,
    /// A quote with all that is inside it.
    Quote,
    /// The target of links with a label: `[label]: address`.
    Definition,
    /// All other text.
    Paragraph,
}

/// How a block or a text ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum End {
    /// It is all there.
    Complete,
    /// Somebody stopped it, or something failed.
    Interrupted,
    /// The model reached its limit for output.
    Cut,
}

/// One step in the life of a block: it opens, gets text one or more times, and closes.
///
/// Blocks come one after the other. A block closes before the next one opens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Op {
    /// A block starts.
    Open {
        /// The number of the block. It is higher than all numbers before it.
        block: u64,
        /// What the block is.
        kind: Kind,
        /// The language of the code, or the registered name of a [`Kind::Whole`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// Text that comes after the text that the block has already.
    Text {
        /// The number of the block.
        block: u64,
        /// The new text.
        text: String,
    },
    /// The block is finished. It never changes again.
    Close {
        /// The number of the block.
        block: u64,
        /// How it ended.
        end: End,
        /// The labels that a [`Kind::Definition`] gives a target to.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        defines: Vec<String>,
        /// Whether a [`Kind::Whole`] can be used. The cutter says `false` when the fence was never closed. For the
        /// others it says nothing: a program that knows the content can write its result here.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        valid: Option<bool>,
    },
}

impl Op {
    /// The number of the block.
    #[must_use]
    pub fn block(&self) -> u64 {
        match self {
            Self::Open { block, .. } | Self::Text { block, .. } | Self::Close { block, .. } => {
                *block
            }
        }
    }
}

/// What a program can choose about the cut.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Rules {
    /// The names of the fences that go out only in one piece.
    #[serde(default)]
    pub whole: BTreeSet<String>,
}

impl Rules {
    /// Rules without a registered name.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers the name of a fence that goes out only in one piece, for example `card`.
    #[must_use]
    pub fn whole(mut self, name: impl Into<String>) -> Self {
        self.whole.insert(name.into());
        self
    }
}
