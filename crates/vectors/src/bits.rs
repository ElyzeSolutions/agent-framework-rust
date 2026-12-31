//! A vector of bits.

use agent_framework_types::{Error, ErrorKind, Result};

/// A vector of bits. The first bit is the highest one of the first byte, as the embedding services send it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Bits {
    bytes: Vec<u8>,
    len: usize,
}

impl Bits {
    /// Eight bits for each byte.
    #[must_use]
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        let len = bytes.len().saturating_mul(8);
        Self { bytes, len }
    }

    /// Reads a text of `0` and `1`.
    ///
    /// # Errors
    ///
    /// The text has another letter.
    pub fn parse(text: &str) -> Result<Self> {
        let bits = text.chars().map(|bit| match bit {
            '0' => Ok(false),
            '1' => Ok(true),
            _ => Err(Error::new(
                ErrorKind::InvalidValue,
                "A vector of bits must contain only 0 and 1.",
            )),
        });
        bits.collect()
    }

    /// The bytes. When the number of bits is not a multiple of eight, the last byte ends with zeros.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The number of bits.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// True without bits.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The bits, the first one first.
    pub fn iter(&self) -> impl Iterator<Item = bool> {
        let all = self.bytes.iter().flat_map(|byte| {
            let byte = *byte;
            (0..8).rev().map(move |place| byte >> place & 1 == 1)
        });
        all.take(self.len)
    }
}

/// The text of `0` and `1`.
impl std::fmt::Display for Bits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.iter()
            .try_for_each(|bit| f.write_str(if bit { "1" } else { "0" }))
    }
}

impl FromIterator<bool> for Bits {
    fn from_iter<I: IntoIterator<Item = bool>>(bits: I) -> Self {
        let mut all = Self::default();
        for bit in bits {
            let place = all.len % 8;
            if place == 0 {
                all.bytes.push(0);
            }
            if let (true, Some(byte)) = (bit, all.bytes.last_mut()) {
                *byte |= 0b1000_0000 >> place;
            }
            all.len += 1;
        }
        all
    }
}
