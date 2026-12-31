//! Reads YAML as a [`Value`], with limits for a document from outside.
//!
//! Words without quotes have the same meaning as in the YAML reader of Python: `yes` and `on` are true, `~` is blank. Two things are
//! stricter: a key that is there two times is an error, and a time such as `12:30` stays a text.

use std::collections::HashMap;

use agent_framework_core::types::{Error, ErrorKind, Result};
use saphyr_parser::{Event, Parser, ScalarStyle, Span, StrInput, Tag};

use crate::value::{Number, Record, Value};

/// The most characters of a document.
pub(crate) const MAX_BYTES: usize = 4 * 1024 * 1024;
/// The most levels, with the document itself as the first one.
const MAX_DEPTH: usize = 64;
/// The most values. A value counts again at each alias.
const MAX_NODES: usize = 100_000;

/// Reads one YAML document. An empty one is blank.
///
/// # Errors
///
/// The text is no YAML, it has more than one document, a tag of a program or a key two times, or it is too large.
pub fn from_yaml(text: &str) -> Result<Value> {
    if text.len() > MAX_BYTES {
        return Err(invalid(&format!(
            "the document has more than {MAX_BYTES} bytes"
        )));
    }
    let mut reader = Reader {
        events: Parser::new_from_str(text.strip_prefix('\u{FEFF}').unwrap_or(text)),
        anchors: HashMap::new(),
        nodes: 0,
        bytes: 0,
        at: Span::default(),
    };
    reader.document()
}

fn invalid(reason: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, format!("Invalid YAML: {reason}"))
}

struct Reader<'a> {
    events: Parser<'a, StrInput<'a>>,
    anchors: HashMap<usize, (Value, Size)>,
    nodes: usize,
    bytes: usize,
    at: Span,
}

#[derive(Clone, Copy)]
struct Size {
    nodes: usize,
    bytes: usize,
}

impl<'a> Reader<'a> {
    fn document(&mut self) -> Result<Value> {
        let mut found = None;
        while let Some(event) = self.next()? {
            match event {
                Event::Nothing
                | Event::StreamStart
                | Event::DocumentStart(_)
                | Event::DocumentEnd => {}
                Event::StreamEnd => break,
                _ if found.is_some() => return Err(self.error("there is more than one document")),
                event => found = Some(self.value(event, 1)?),
            }
        }
        Ok(found.unwrap_or_default())
    }

    fn next(&mut self) -> Result<Option<Event<'a>>> {
        match self.events.next_event() {
            Some(Ok((event, span))) => {
                self.at = span;
                Ok(Some(event))
            }
            Some(Err(error)) => Err(invalid(&error.to_string())),
            None => Ok(None),
        }
    }

    fn inner(&mut self) -> Result<Event<'a>> {
        self.next()?
            .ok_or_else(|| self.error("the document ends too early"))
    }

    fn error(&self, reason: &str) -> Error {
        invalid(&format!("{reason} (line {})", self.at.start.line()))
    }

    fn count(&mut self, size: Size) -> Result<()> {
        self.nodes = self.nodes.saturating_add(size.nodes);
        self.bytes = self.bytes.saturating_add(size.bytes);
        if self.nodes > MAX_NODES {
            return Err(self.error(&format!("there are more than {MAX_NODES} values")));
        }
        if self.bytes > MAX_BYTES {
            return Err(self.error(&format!("the values have more than {MAX_BYTES} bytes")));
        }
        Ok(())
    }

    /// The value that starts with this event. `depth` is its own level.
    fn value(&mut self, event: Event<'a>, depth: usize) -> Result<Value> {
        if depth > MAX_DEPTH {
            return Err(self.error(&format!("there are more than {MAX_DEPTH} levels")));
        }
        let before = Size {
            nodes: self.nodes,
            bytes: self.bytes,
        };
        let (value, anchor) = match event {
            Event::Alias(anchor) => {
                let Some((value, size)) = self.anchors.get(&anchor) else {
                    return Err(self.error("an alias is inside of its own target"));
                };
                let (size, value) = (*size, value.clone());
                self.count(size)?;
                return Ok(value);
            }
            Event::Scalar(text, style, anchor, tag) => {
                self.count(Size {
                    nodes: 1,
                    bytes: text.len(),
                })?;
                (self.scalar(&text, style, tag.as_deref())?, anchor)
            }
            Event::SequenceStart(anchor, tag) => {
                self.check_tag(tag.as_deref(), "seq")?;
                self.count(Size { nodes: 1, bytes: 0 })?;
                let mut items = Vec::new();
                loop {
                    match self.inner()? {
                        Event::SequenceEnd => break,
                        event => items.push(self.value(event, depth + 1)?),
                    }
                }
                (Value::Table(items), anchor)
            }
            Event::MappingStart(anchor, tag) => {
                self.check_tag(tag.as_deref(), "map")?;
                self.count(Size { nodes: 1, bytes: 0 })?;
                (Value::Record(self.mapping(depth)?), anchor)
            }
            _ => return Err(self.error("a value is missing")),
        };
        // Zero says that there is no anchor.
        if anchor != 0 {
            let size = Size {
                nodes: self.nodes - before.nodes,
                bytes: self.bytes - before.bytes,
            };
            self.anchors.insert(anchor, (value.clone(), size));
        }
        Ok(value)
    }

    fn mapping(&mut self, depth: usize) -> Result<Record> {
        let mut record = Record::new();
        let mut merged = Vec::new();
        loop {
            let (key, is_merge) = match self.inner()? {
                Event::MappingEnd => break,
                Event::Scalar(text, style, ..) => {
                    let is_merge = style == ScalarStyle::Plain && text == "<<";
                    (text.into_owned(), is_merge)
                }
                _ => return Err(self.error("a key must be a text")),
            };
            self.count(Size {
                nodes: 0,
                bytes: key.len(),
            })?;
            let event = self.inner()?;
            let value = self.value(event, depth + 1)?;
            if is_merge {
                merged.push(value);
            } else if record.contains(&key) {
                return Err(self.error(&format!("the key '{key}' is there two times")));
            } else {
                record.insert(key, value);
            }
        }
        for value in merged {
            self.merge(&mut record, value)?;
        }
        Ok(record)
    }

    /// Adds the entries that the mapping does not have itself. Of two sources, the first one wins.
    fn merge(&self, record: &mut Record, value: Value) -> Result<()> {
        match value {
            Value::Record(source) => {
                for (key, value) in source {
                    if !record.contains(&key) {
                        record.insert(key, value);
                    }
                }
                Ok(())
            }
            Value::Table(sources) if sources.iter().all(|item| item.as_record().is_some()) => {
                sources
                    .into_iter()
                    .try_for_each(|source| self.merge(record, source))
            }
            _ => Err(self.error("a merge key needs a mapping")),
        }
    }

    fn check_tag(&self, tag: Option<&Tag>, wanted: &str) -> Result<()> {
        match tag.map(standard) {
            None | Some(Some("")) => Ok(()),
            Some(Some(name)) if name == wanted => Ok(()),
            _ => Err(self.error("the tag of a value is not supported")),
        }
    }

    fn scalar(&self, text: &str, style: ScalarStyle, tag: Option<&Tag>) -> Result<Value> {
        let found = match tag.map(standard) {
            None if style == ScalarStyle::Plain => return Ok(plain(text)),
            None | Some(Some("" | "str")) => return Ok(text.into()),
            Some(Some("null")) => Some(Value::Blank),
            Some(Some("bool")) => boolean(text).map(Value::Boolean),
            Some(Some("int")) => whole(text).map(Value::Number),
            Some(Some("float")) => fraction(text).or_else(|| whole(text)).map(Value::Number),
            Some(_) => None,
        };
        found.ok_or_else(|| self.error("the tag of a value is not supported"))
    }
}

/// The name of a standard type, `""` for `!`, and none for each other tag.
fn standard(tag: &Tag) -> Option<&str> {
    const STANDARD: &str = "tag:yaml.org,2002:";
    match tag.handle.as_str() {
        STANDARD => Some(&tag.suffix),
        "" => tag.suffix.strip_prefix(STANDARD),
        "!" if tag.suffix.is_empty() => Some(""),
        _ => None,
    }
}

fn plain(text: &str) -> Value {
    if matches!(text, "" | "~" | "null" | "Null" | "NULL") {
        return Value::Blank;
    }
    if let Some(value) = boolean(text) {
        return Value::Boolean(value);
    }
    match whole(text).or_else(|| fraction(text)) {
        Some(number) => Value::Number(number),
        None => text.into(),
    }
}

fn boolean(text: &str) -> Option<bool> {
    match text {
        "yes" | "Yes" | "YES" | "true" | "True" | "TRUE" | "on" | "On" | "ON" => Some(true),
        "no" | "No" | "NO" | "false" | "False" | "FALSE" | "off" | "Off" | "OFF" => Some(false),
        _ => None,
    }
}

/// `12`, `-12`, `1_000`, `0x1F`, and `017` as a number with the base 8.
fn whole(text: &str) -> Option<Number> {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", text.strip_prefix('+').unwrap_or(text)),
    };
    if !digits.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let digits = digits.replace('_', "");
    if !digits.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    let with_base = |digits: &str, base| i64::from_str_radix(&format!("{sign}{digits}"), base).ok();
    if let Some(digits) = digits.strip_prefix("0x") {
        return with_base(digits, 16).map(Number::from);
    }
    if digits.len() > 1 && digits.starts_with('0') {
        return with_base(&digits, 8).map(Number::from);
    }
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Number::parse(&format!("{sign}{digits}"))
}

/// `1.5`, `.5`, `1.5e+3`. Without a point it is a text, as in Python.
fn fraction(text: &str) -> Option<Number> {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let (before, after) = digits.split_once('.')?;
    let is_number = |text: &str| {
        text.bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'_')
    };
    let after = match after.split_once(['e', 'E']) {
        Some((after, exponent)) => {
            let exponent = exponent.strip_prefix(['-', '+'])?;
            if exponent.is_empty() || !exponent.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            after
        }
        None => after,
    };
    if !is_number(before)
        || !is_number(after)
        || !(before.starts_with(|c: char| c.is_ascii_digit())
            || (before.is_empty() && after.starts_with(|c: char| c.is_ascii_digit())))
    {
        return None;
    }
    text.replace('_', "")
        .parse()
        .ok()
        .and_then(Number::from_f64)
}
