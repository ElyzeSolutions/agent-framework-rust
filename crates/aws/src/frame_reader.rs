//! Cuts an event stream into its messages.
//!
//! A message has two lengths, a checksum of them, headers, data and a checksum of all. All numbers are big-endian.

use bytes::{Buf as _, BytesMut};

use crate::frame::{BrokenFrame, Frame, texts};

/// The lengths and their checksum.
pub(crate) const PRELUDE: usize = 12;
/// The checksum at the end.
pub(crate) const CHECKSUM: usize = 4;
/// A service sends messages up to 16 MiB. A longer one is no message, and nobody waits for its end.
pub(crate) const LONGEST: usize = 24 * 1024 * 1024;

/// Reads messages from the parts of a body, wherever the parts are cut.
#[derive(Debug, Default)]
pub struct FrameReader(BytesMut);

impl FrameReader {
    /// Adds the next part of the body.
    pub fn push(&mut self, part: &[u8]) {
        self.0.extend_from_slice(part);
    }

    /// The next message that is complete. `None`: more of the body must come first.
    ///
    /// # Errors
    ///
    /// The bytes are no event stream. No later message can be read then.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, BrokenFrame> {
        let Some(mut prelude) = self.0.get(..PRELUDE) else {
            return Ok(None);
        };
        let sum = crc(prelude.get(..8).unwrap_or_default());
        let (all, headers) = (length(prelude.get_u32()), length(prelude.get_u32()));
        let is_right = prelude.get_u32() == sum && all <= LONGEST;
        let rest = all.checked_sub(PRELUDE + CHECKSUM).filter(|_| is_right);
        let Some(payload) = rest.and_then(|rest| rest.checked_sub(headers)) else {
            return Err(BrokenFrame("its lengths are wrong"));
        };
        if self.0.len() < all {
            return Ok(None);
        }
        let mut frame = self.0.split_to(all).freeze();
        let sum = crc(frame.get(..all - CHECKSUM).unwrap_or_default());
        frame.advance(PRELUDE);
        let headers = frame.split_to(headers);
        let payload = frame.split_to(payload);
        if frame.get_u32() != sum {
            return Err(BrokenFrame("its checksum is wrong"));
        }
        let headers = texts(headers).ok_or(BrokenFrame("its headers are wrong"))?;
        Ok(Some(Frame { headers, payload }))
    }

    /// True when a message began and is not complete. At the end of the body this means that something is missing.
    #[must_use]
    pub fn is_cut(&self) -> bool {
        !self.0.is_empty()
    }
}

fn length(number: u32) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

/// The rest of each byte, for [`crc`].
const TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut byte = 0;
    while byte < 256 {
        #[expect(clippy::cast_possible_truncation, reason = "a byte fits")]
        let mut sum = byte as u32;
        let mut bit = 0;
        while bit < 8 {
            sum = (sum >> 1) ^ (0xEDB8_8320 & (sum & 1).wrapping_neg());
            bit += 1;
        }
        #[expect(clippy::indexing_slicing, reason = "the loop ends at the length")]
        {
            table[byte] = sum;
        }
        byte += 1;
    }
    table
};

/// CRC-32 as in zip files.
pub(crate) fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |sum, byte| {
        let place = usize::from(sum.to_le_bytes()[0] ^ byte);
        (sum >> 8) ^ TABLE.get(place).copied().unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::crc;

    #[test]
    fn the_checksum_is_the_known_one() {
        assert_eq!(crc(b"123456789"), 0xCBF4_3926);
    }
}
