//! How large a formula may be.

/// The most levels that are safe: the reader calls itself for each one.
const MOST_LEVELS: usize = 64;

/// How large a formula of a definition may be. A definition can come from a person that the program does not trust, so it needs a limit.
///
/// The defaults are 10,000 characters and 64 levels. The work of a formula has its own limit, which does not change.
///
/// ```
/// use agent_framework_declarative::{Formula, FormulaErrorKind, FormulaLimits};
///
/// let limits = FormulaLimits::default().length(10);
/// assert!(Formula::parse_within("1 + 1", limits).is_ok());
/// let error = Formula::parse_within("1 + 1 + 1 + 1", limits).unwrap_err();
/// assert_eq!(error.kind(), FormulaErrorKind::Limit);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormulaLimits {
    length: usize,
    depth: usize,
}

impl Default for FormulaLimits {
    fn default() -> Self {
        Self {
            length: 10_000,
            depth: MOST_LEVELS,
        }
    }
}

impl FormulaLimits {
    /// The most characters of a formula, without its `=`.
    #[must_use]
    pub fn length(mut self, characters: usize) -> Self {
        self.length = characters;
        self
    }

    /// The most levels of brackets, calls and signs, at most 64. A formula without any of them has one level.
    #[must_use]
    pub fn depth(mut self, levels: usize) -> Self {
        self.depth = levels.min(MOST_LEVELS);
        self
    }

    pub(super) fn max_depth(self) -> usize {
        self.depth
    }

    /// The most characters, when the text has more.
    pub(crate) fn passed_by(self, text: &str) -> Option<usize> {
        // A character has at least one byte, so most texts need no count.
        let is_long = text.len() > self.length && text.chars().count() > self.length;
        is_long.then_some(self.length)
    }
}
