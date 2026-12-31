//! The names of indexes and records. The Python version uses the same ones.
//!
//! A name is written with hexadecimal digits, so no sign in it can mean something in a pattern or reach the records of another collection.

use agent_framework_types::Result;

use crate::error::wrong;
use crate::hex::hex_of;

const LONGEST_NAME: usize = 256;

/// The names inside of one namespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Names {
    indexes: String,
    records: String,
}

/// The names of one collection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CollectionNames {
    pub(super) index: String,
    /// What each key of a record starts with.
    pub(super) prefix: String,
}

impl Names {
    pub(super) fn new(namespace: &str) -> Result<Self> {
        let base = format!("af:vector:{}", hex(namespace)?);
        Ok(Self {
            indexes: format!("{base}:index:"),
            records: format!("{base}:data:"),
        })
    }

    pub(super) fn of(&self, collection: &str) -> Result<CollectionNames> {
        let name = hex(collection)?;
        Ok(CollectionNames {
            index: format!("{}{name}", self.indexes),
            prefix: format!("{}{name}:", self.records),
        })
    }

    /// The collection of an index. `None` for an index of somebody else.
    pub(super) fn collection_of(&self, index: &[u8]) -> Option<String> {
        let digits = index.strip_prefix(self.indexes.as_bytes())?;
        if digits.is_empty() || digits.len() > 2 * LONGEST_NAME {
            return None;
        }
        let (pairs, rest) = digits.as_chunks::<2>();
        let bytes = pairs
            .iter()
            .map(|[high, low]| Some(digit(*high)? << 4 | digit(*low)?));
        let name = String::from_utf8(bytes.collect::<Option<_>>()?).ok()?;
        rest.is_empty().then_some(name)
    }
}

fn hex(name: &str) -> Result<String> {
    if name.is_empty() || name.len() > LONGEST_NAME {
        return wrong("Redis namespace and collection names must contain 1 to 256 UTF-8 bytes.");
    }
    Ok(hex_of(name.as_bytes()))
}

/// Capital letters are not the form that this crate writes.
fn digit(letter: u8) -> Option<u8> {
    match letter {
        b'0'..=b'9' => Some(letter - b'0'),
        b'a'..=b'f' => Some(letter - b'a' + 10),
        _ => None,
    }
}
