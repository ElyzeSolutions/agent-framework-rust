//! How large the state of a workflow may be.

use agent_framework_core::types::{Error, ErrorKind, Result};

use crate::value::Value;

/// How large the state of a workflow may be. Values can come from a model or from a service, so they need a limit.
///
/// The defaults are the ones of the other frameworks: 64 levels, 10,000 values and names, and 1,048,576 characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateLimits {
    depth: usize,
    nodes: usize,
    characters: usize,
}

impl Default for StateLimits {
    fn default() -> Self {
        Self {
            depth: 64,
            nodes: 10_000,
            characters: 1_048_576,
        }
    }
}

impl StateLimits {
    /// The most levels of records and tables, at most 100.
    #[must_use]
    pub fn depth(mut self, levels: usize) -> Self {
        self.depth = levels.min(100);
        self
    }

    /// The most values and names.
    #[must_use]
    pub fn nodes(mut self, nodes: usize) -> Self {
        self.nodes = nodes;
        self
    }

    /// The most characters of all texts and names together.
    #[must_use]
    pub fn characters(mut self, characters: usize) -> Self {
        self.characters = characters;
        self
    }

    pub(super) fn max_characters(self) -> usize {
        self.characters
    }

    /// # Errors
    ///
    /// The size is over a limit.
    pub(super) fn check(self, size: Size) -> Result<()> {
        if size.nodes > self.nodes {
            return Err(over("node"));
        }
        if size.characters > self.characters {
            return Err(over("text size"));
        }
        Ok(())
    }

    /// The size of a value at this level. A value that is too deep is not read to its end.
    ///
    /// # Errors
    ///
    /// The value has too many levels.
    pub(super) fn measure(self, value: &Value, level: usize) -> Result<Size> {
        if level > self.depth {
            return Err(over("depth"));
        }
        let mut size = Size::default();
        match value {
            Value::Text(text) => size = Size::of(text),
            Value::Record(record) => {
                size.nodes = 1;
                for (name, value) in record.iter() {
                    size.add(Size::of(name));
                    size.add(self.measure(value, level + 1)?);
                }
            }
            Value::Table(rows) => {
                size.nodes = 1;
                for row in rows {
                    size.add(self.measure(row, level + 1)?);
                }
            }
            _ => size.nodes = 1,
        }
        Ok(size)
    }
}

fn over(limit: &str) -> Error {
    let message = format!("PowerFx state exceeds the {limit} budget");
    Error::new(ErrorKind::InvalidValue, message)
}

/// The size of a value with its parts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Size {
    nodes: usize,
    characters: usize,
}

impl Size {
    /// The size of one text or name.
    pub(super) fn of(text: &str) -> Self {
        Self {
            nodes: 1,
            characters: text.chars().count(),
        }
    }

    pub(super) fn add(&mut self, other: Self) {
        self.nodes = self.nodes.saturating_add(other.nodes);
        self.characters = self.characters.saturating_add(other.characters);
    }

    pub(super) fn subtract(&mut self, other: Self) {
        self.nodes = self.nodes.saturating_sub(other.nodes);
        self.characters = self.characters.saturating_sub(other.characters);
    }
}
