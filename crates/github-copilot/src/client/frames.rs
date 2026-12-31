//! A limit for the messages of the program.
//!
//! Each message has a head with its length. The SDK believes any length, so this reader looks at the heads before the SDK gets them.

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncRead, ReadBuf};

/// The most bytes of one line in a head.
const HEAD: usize = 1024;
const LENGTH: &[u8] = b"content-length:";

pub(super) struct Frames<R> {
    inner: R,
    limit: usize,
    place: Place,
}

enum Place {
    /// In a line of a head, with the length that a line before it said.
    Head { line: Vec<u8>, length: usize },
    /// In a message, with this many bytes left.
    Body(usize),
}

impl<R> Frames<R> {
    pub(super) fn new(inner: R, limit: usize) -> Self {
        Self {
            inner,
            limit,
            place: Place::Head {
                line: Vec::new(),
                length: 0,
            },
        }
    }

    /// Follows the messages through these new bytes.
    fn follow(&mut self, mut new: &[u8]) -> io::Result<()> {
        while !new.is_empty() {
            match &mut self.place {
                Place::Body(left) => {
                    let count = (*left).min(new.len());
                    *left -= count;
                    new = new.get(count..).unwrap_or_default();
                    if *left == 0 {
                        self.place = Place::Head {
                            line: Vec::new(),
                            length: 0,
                        };
                    }
                }
                Place::Head { line, length } => {
                    let end = new.iter().position(|byte| *byte == b'\n');
                    let count = end.map_or(new.len(), |end| end + 1);
                    let (part, rest) = new.split_at_checked(count).unwrap_or((new, &[]));
                    if line.len() + part.len() > HEAD {
                        return Err(refuse(
                            "GitHub Copilot sent a head that is too long.".into(),
                        ));
                    }
                    line.extend_from_slice(part);
                    new = rest;
                    if end.is_none() {
                        continue;
                    }
                    let is_end = line.trim_ascii().is_empty();
                    if let Some(said) = length_of(line) {
                        *length = said;
                    }
                    line.clear();
                    if *length > self.limit {
                        return Err(refuse(format!(
                            "GitHub Copilot sent a message of {length} bytes. The limit is {}.",
                            self.limit
                        )));
                    }
                    if is_end && *length > 0 {
                        self.place = Place::Body(*length);
                    }
                }
            }
        }
        Ok(())
    }
}

fn refuse(text: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text)
}

/// The length that this line says. A number that is no length counts as the greatest one, so nobody can hide a length.
fn length_of(line: &[u8]) -> Option<usize> {
    let (name, value) = line.split_at_checked(LENGTH.len())?;
    if !name.eq_ignore_ascii_case(LENGTH) {
        return None;
    }
    let value = std::str::from_utf8(value).unwrap_or_default();
    Some(value.trim().parse().unwrap_or(usize::MAX))
}

impl<R: AsyncRead + Unpin> AsyncRead for Frames<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        out: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = out.filled().len();
        ready!(Pin::new(&mut self.inner).poll_read(context, out))?;
        let new = out.filled().get(before..).unwrap_or_default();
        Poll::Ready(self.follow(new))
    }
}
