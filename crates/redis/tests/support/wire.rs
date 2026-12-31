//! The protocol RESP2.

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};

/// The parts of a command.
pub type Words = Vec<Vec<u8>>;

#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Ok,
    /// A short text. The driver refuses one that is not UTF-8.
    Word(Vec<u8>),
    Number(i64),
    Bytes(Vec<u8>),
    Nil,
    /// The answer of a transaction that did not run.
    NoList,
    List(Vec<Reply>),
    Error(String),
}

impl Reply {
    pub fn text(text: impl AsRef<[u8]>) -> Self {
        Self::Bytes(text.as_ref().to_vec())
    }

    pub fn word(word: impl AsRef<[u8]>) -> Self {
        Self::Word(word.as_ref().to_vec())
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self::Error(text.into())
    }

    pub fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Ok => out.extend(b"+OK\r\n"),
            Self::Word(word) => {
                out.push(b'+');
                out.extend(word);
                out.extend(b"\r\n");
            }
            Self::Number(number) => out.extend(format!(":{number}\r\n").bytes()),
            Self::Bytes(bytes) => {
                out.extend(format!("${}\r\n", bytes.len()).bytes());
                out.extend(bytes);
                out.extend(b"\r\n");
            }
            Self::Nil => out.extend(b"$-1\r\n"),
            Self::NoList => out.extend(b"*-1\r\n"),
            Self::List(items) => {
                out.extend(format!("*{}\r\n", items.len()).bytes());
                for item in items {
                    item.write(out);
                }
            }
            Self::Error(text) => out.extend(format!("-{text}\r\n").bytes()),
        }
    }
}

/// `None`: the client closed the connection.
pub async fn read(input: &mut (impl AsyncBufRead + Unpin)) -> Option<Words> {
    let count = number(input, b'*').await?;
    let mut words = Vec::with_capacity(count);
    for _ in 0..count {
        let mut word = vec![0; number(input, b'$').await? + 2];
        input.read_exact(&mut word).await.ok()?;
        word.truncate(word.len() - 2);
        words.push(word);
    }
    Some(words)
}

async fn number(input: &mut (impl AsyncBufRead + Unpin), sign: u8) -> Option<usize> {
    let mut line = Vec::new();
    input.read_until(b'\n', &mut line).await.ok()?;
    let line = line.strip_prefix(&[sign])?.strip_suffix(b"\r\n")?;
    std::str::from_utf8(line).ok()?.parse().ok()
}

/// A command as a text, for a comparison. Bytes that are no text show as `\x..`.
pub fn show(words: &[Vec<u8>]) -> String {
    let words = words.iter().map(|word| match std::str::from_utf8(word) {
        Ok(text) => text.to_owned(),
        Err(_) => word.escape_ascii().to_string(),
    });
    words.collect::<Vec<_>>().join(" ")
}
