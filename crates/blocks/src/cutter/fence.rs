//! Fences around code.

use serde::{Deserialize, Serialize};

use crate::Rules;

/// The longest name of a language that goes out with a block.
const NAME: usize = 100;

/// An open fence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Fence {
    sign: char,
    length: usize,
    /// Its name is registered, so its text goes out only in one piece.
    pub(super) whole: bool,
}

impl Fence {
    /// Reads the first line of a fence. The second value is the first word after the signs.
    pub(super) fn open(text: &str, rules: &Rules) -> Option<(Self, Option<String>)> {
        let sign = text
            .chars()
            .next()
            .filter(|sign| matches!(sign, '`' | '~'))?;
        let info = text.trim_start_matches(sign);
        let length = text.len() - info.len();
        if length < 3 || (sign == '`' && info.contains('`')) {
            return None;
        }
        let name = info.split_whitespace().next();
        let whole = name.is_some_and(|name| rules.whole.contains(name));
        let name = name
            .filter(|name| whole || name.len() <= NAME)
            .map(str::to_owned);
        Some((
            Self {
                sign,
                length,
                whole,
            },
            name,
        ))
    }

    /// Whether this text is the last line of the fence.
    pub(super) fn closes(&self, text: &str) -> bool {
        let rest = text.trim_start_matches(self.sign);
        text.len() - rest.len() >= self.length
            && rest
                .bytes()
                .all(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
    }
}
