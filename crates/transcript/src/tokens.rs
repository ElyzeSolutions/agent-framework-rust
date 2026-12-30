//! Counting tokens.

/// Counts the tokens of a text.
pub trait Tokenizer: Send + Sync {
    /// The number of tokens.
    fn count(&self, text: &str) -> u64;
}

/// One token for four letters, at least one. It needs no table of a model.
#[derive(Debug, Clone, Copy, Default)]
pub struct CharacterEstimate;

impl Tokenizer for CharacterEstimate {
    fn count(&self, text: &str) -> u64 {
        let letters = u64::try_from(text.chars().count()).unwrap_or(u64::MAX);
        (letters / 4).max(1)
    }
}
