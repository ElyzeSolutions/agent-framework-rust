//! Reads a `.env` file in the same way as python-dotenv.

use std::collections::BTreeMap;
use std::io;

use tracing::warn;

use super::Environment;

/// The text of a file. Programs on Windows write UTF-16, with a mark at the start.
pub(super) fn decode(bytes: Vec<u8>) -> io::Result<String> {
    let wrong = |error| io::Error::new(io::ErrorKind::InvalidData, error);
    let (rest, read): (_, fn([u8; 2]) -> u16) = match bytes.as_slice() {
        [0xff, 0xfe, rest @ ..] => (rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => (rest, u16::from_be_bytes),
        // This error holds the bytes, and `io::Error` would show them: they can be a secret.
        _ => return String::from_utf8(bytes).map_err(|_| wrong("the text is not UTF-8")),
    };
    let (pairs, rest) = rest.as_chunks::<2>();
    let units = pairs.iter().map(|pair| read(*pair));
    let text: Result<String, _> = char::decode_utf16(units).collect();
    match text {
        Ok(text) if rest.is_empty() => Ok(text),
        _ => Err(wrong("the text is not UTF-16")),
    }
}

/// The values of a file. A line that nobody can read is left out, and the log has its number.
pub(super) fn read(text: &str, environment: &Environment) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut reader = Reader { rest: text };
    while !reader.rest.is_empty() {
        let line = text.get(..text.len() - reader.rest.len());
        let line = line.map_or(0, |before| before.matches('\n').count() + 1);
        match reader.entry() {
            Ok(Some((name, value))) => {
                let value = fill(&value, &values, environment);
                values.insert(name, value);
            }
            Ok(None) => {}
            Err(NotReadable) => {
                warn!(line, "A line of the .env file cannot be read.");
                reader.skip_line();
            }
        }
    }
    values
}

struct NotReadable;

struct Reader<'a> {
    rest: &'a str,
}

impl Reader<'_> {
    /// One line, or more lines when a value with quotes has them. `None` for a line without a value.
    fn entry(&mut self) -> Result<Option<(String, String)>, NotReadable> {
        self.rest = self.rest.trim_start();
        if self.rest.is_empty() || self.rest.starts_with('#') {
            self.skip_line();
            return Ok(None);
        }
        let start = self.rest;
        if let Some(rest) = self.rest.strip_prefix("export") {
            let after = rest.trim_start_matches([' ', '\t']);
            // `export=1` is a value with the name `export`.
            if after.len() < rest.len() && !after.starts_with('=') {
                self.rest = after;
            }
        }
        let name = self.name().inspect_err(|_| self.rest = start)?;
        self.skip_spaces();
        let Some(rest) = self.rest.strip_prefix('=') else {
            self.end_of_line().inspect_err(|_| self.rest = start)?;
            return Ok(None);
        };
        self.rest = rest;
        self.skip_spaces();
        let value = match self.rest.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let value = self.quoted(quote).inspect_err(|_| self.rest = start)?;
                self.end_of_line().inspect_err(|_| self.rest = start)?;
                value
            }
            _ => self.plain(),
        };
        Ok(Some((name, value)))
    }

    fn name(&mut self) -> Result<String, NotReadable> {
        if let Some(rest) = self.rest.strip_prefix('\'') {
            let (name, rest) = rest.split_once('\'').ok_or(NotReadable)?;
            self.rest = rest;
            return Ok(name.to_owned());
        }
        let end = self
            .rest
            .find(|c: char| c == '=' || c == '#' || c.is_whitespace());
        let (name, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        self.rest = rest;
        if name.is_empty() {
            return Err(NotReadable);
        }
        Ok(name.to_owned())
    }

    /// A value without quotes ends at the end of the line, or at a space with `#` behind it.
    fn plain(&mut self) -> String {
        let end = self.rest.find(['\r', '\n']).unwrap_or(self.rest.len());
        let (line, rest) = self.rest.split_at(end);
        self.rest = rest;
        let mut before = ' ';
        let comment = line.char_indices().find(|(_, letter)| {
            let is_comment = *letter == '#' && before.is_whitespace();
            before = *letter;
            is_comment
        });
        let value = comment.and_then(|(start, _)| line.get(..start));
        value.unwrap_or(line).trim_end().to_owned()
    }

    fn quoted(&mut self, quote: char) -> Result<String, NotReadable> {
        let mut value = String::new();
        let mut letters = self.rest.chars();
        letters.next();
        while let Some(letter) = letters.next() {
            if letter == quote {
                self.rest = letters.as_str();
                return Ok(value);
            }
            if letter != '\\' {
                value.push(letter);
                continue;
            }
            let escaped = letters.next().ok_or(NotReadable)?;
            let meaning = match escaped {
                '\\' | '\'' => Some(escaped),
                _ if quote == '\'' => None,
                '"' => Some('"'),
                'n' => Some('\n'),
                'r' => Some('\r'),
                't' => Some('\t'),
                'a' => Some('\u{7}'),
                'b' => Some('\u{8}'),
                'f' => Some('\u{c}'),
                'v' => Some('\u{b}'),
                _ => None,
            };
            if let Some(meaning) = meaning {
                value.push(meaning);
            } else {
                value.extend(['\\', escaped]);
            }
        }
        Err(NotReadable)
    }

    fn skip_spaces(&mut self) {
        let is_space = |c: char| c.is_whitespace() && c != '\r' && c != '\n';
        self.rest = self.rest.trim_start_matches(is_space);
    }

    /// Only a comment can follow.
    fn end_of_line(&mut self) -> Result<(), NotReadable> {
        self.skip_spaces();
        if self.rest.is_empty() || self.rest.starts_with(['#', '\r', '\n']) {
            self.skip_line();
            return Ok(());
        }
        Err(NotReadable)
    }

    fn skip_line(&mut self) {
        let end = self.rest.find(['\r', '\n']).unwrap_or(self.rest.len());
        self.rest = self.rest.get(end..).unwrap_or_default().trim_start();
    }
}

/// Puts other values in the place of `${NAME}` and `${NAME:-default}`. An unknown name gives an empty text.
fn fill(value: &str, known: &BTreeMap<String, String>, environment: &Environment) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some((before, after)) = rest.split_once("${") {
        out.push_str(before);
        let Some((inside, behind)) = after.split_once('}') else {
            out.push_str("${");
            out.push_str(after);
            return out;
        };
        let (name, default) = inside.split_once(":-").unwrap_or((inside, ""));
        let found = known.get(name).cloned().or_else(|| environment.get(name));
        out.push_str(found.as_deref().unwrap_or(default));
        rest = behind;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> Option<String> {
        let values = read(text, &Environment::empty().with("HOME", "/home/a"));
        let mut lines = values.iter().map(|(name, value)| format!("{name}|{value}"));
        let first = lines.next();
        assert_eq!(lines.next(), None);
        first
    }

    #[test]
    fn reads_the_usual_lines_of_a_file() {
        for (line, expected) in [
            ("A=1", Some("A|1")),
            (" export A = one two # note", Some("A|one two")),
            ("A=\"one # two\" # note", Some("A|one # two")),
            ("A='it=is'", Some("A|it=is")),
            ("A=", Some("A|")),
            ("A= # note", Some("A|")),
            ("A=x#y", Some("A|x#y")),
            ("'A'=1", Some("A|1")),
            ("export=1", Some("export|1")),
            ("\u{feff}A=1", Some("A|1")),
            ("A=1\r\n", Some("A|1")),
            ("# A=1", None),
            ("", None),
            ("A", None),
            ("=1", None),
        ] {
            assert_eq!(one(line).as_deref(), expected, "{line}");
        }
    }

    #[test]
    fn reads_quotes_with_escapes_and_more_lines() {
        for (line, expected) in [
            ("A=\"one\\ntwo\"", "A|one\ntwo"),
            ("A='one\\ntwo'", "A|one\\ntwo"),
            ("A='it\\'s'", "A|it's"),
            ("A=\"one\ntwo\"\n", "A|one\ntwo"),
            ("A=\"\\\\\"", "A|\\"),
            ("A=\"\\x\"", "A|\\x"),
        ] {
            assert_eq!(one(line).as_deref(), Some(expected), "{line}");
        }
    }

    #[test]
    fn a_broken_line_does_not_take_the_next_one_with_it() {
        for text in ["B=\"open\nA=1", "B='x' y\nA=1", "B C=2\nA=1", "=\nA=1"] {
            assert_eq!(one(text).as_deref(), Some("A|1"), "{text}");
        }
    }

    #[test]
    fn fills_in_other_values() {
        for (text, expected) in [
            ("A=${HOME}/x", "A|/home/a/x"),
            ("A=${NONE:-b}c", "A|bc"),
            ("A=${NONE}", "A|"),
            ("A=$HOME ${open", "A|$HOME ${open"),
        ] {
            assert_eq!(one(text).as_deref(), Some(expected), "{text}");
        }
        let values = read("A=1\nB=${A}2", &Environment::empty());
        assert_eq!(values.get("B").map(String::as_str), Some("12"));
    }

    #[test]
    fn a_file_can_be_utf_16() {
        let text = "KEY=ü𝄞\n";
        let units: Vec<u16> = "\u{feff}"
            .encode_utf16()
            .chain(text.encode_utf16())
            .collect();
        let little = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        let big = units.iter().flat_map(|unit| unit.to_be_bytes()).collect();
        assert_eq!(decode(little).unwrap(), text);
        assert_eq!(decode(big).unwrap(), text);
        assert_eq!(decode(text.into()).unwrap(), text);
    }

    #[test]
    fn an_error_does_not_show_the_bytes() {
        for bytes in [
            b"KEY=secret\xff".to_vec(),
            b"\xff\xfes\0e".to_vec(),
            b"\xff\xfe\0\xd8".to_vec(),
        ] {
            let error = format!("{:?}", decode(bytes).unwrap_err());
            assert!(
                !error.contains("secret") && !error.contains("115"),
                "{error}"
            );
        }
    }
}
