//! Lines of JSON from a program.

use std::io;

use bytes::{Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt};

/// Cuts what a program writes into lines. It looks at each byte one time. To drop [`Lines::next`] loses nothing.
pub(super) struct Lines<R> {
    from: R,
    buffer: BytesMut,
    /// The bytes at the start of the buffer that have no line end.
    seen: usize,
    limit: usize,
}

impl<R: AsyncRead + Unpin> Lines<R> {
    pub(super) fn new(from: R, limit: usize) -> Self {
        Self {
            from,
            buffer: BytesMut::new(),
            seen: 0,
            limit,
        }
    }

    /// The next line. `None`: the program writes no more. A last line without an end is cut off somewhere, so it is not given.
    pub(super) async fn next(&mut self) -> io::Result<Option<Bytes>> {
        loop {
            let new = self.buffer.iter().skip(self.seen);
            let end = new
                .take(self.limit.saturating_add(1))
                .position(|byte| *byte == b'\n');
            let length = end.map_or(self.buffer.len(), |end| self.seen.saturating_add(end));
            if length > self.limit {
                let text = format!("a line is longer than {} bytes", self.limit);
                return Err(io::Error::new(io::ErrorKind::InvalidData, text));
            }
            if end.is_some() {
                let mut line = self.buffer.split_to(length.saturating_add(1));
                line.truncate(length);
                self.seen = 0;
                return Ok(Some(line.freeze()));
            }
            self.seen = length;
            self.buffer.reserve(8 * 1024);
            if self.from.read_buf(&mut self.buffer).await? == 0 {
                return Ok(None);
            }
        }
    }
}
