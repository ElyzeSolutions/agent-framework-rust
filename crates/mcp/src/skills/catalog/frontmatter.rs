//! Reads the metadata at the top of a `SKILL.md` as JSON, with each field and in the letters of the author.
//!
//! It is stricter than the reader for files. The result must be equal to the metadata of the list, so nothing may be guessed: no double
//! keys, no types, no aliases, and only what is a number in JSON is a number.

use std::borrow::Cow;

use agent_framework_core::types::JsonMap;
use saphyr_parser::{Event, Parser, ScalarStyle, ScanError, StrInput, Tag};
use serde_json::Value;

/// The most levels, with the metadata itself as the first one.
const MAX_DEPTH: usize = 64;

pub(super) fn read(document: &str) -> Result<JsonMap, String> {
    let yaml = yaml_of(document)?;
    let mut reader = Reader(Parser::new_from_str(&yaml));
    let mut first = reader.next()?;
    while matches!(first, Event::StreamStart | Event::DocumentStart(_)) {
        first = reader.next()?;
    }
    let Event::MappingStart(anchor, tag) = first else {
        return Err("SKILL.md frontmatter must be a YAML mapping.".into());
    };
    refuse_marks(anchor, tag.as_deref())?;
    let metadata = reader.mapping(1)?;
    // A second document must not be ignored.
    while let Some(event) = reader.0.next_event() {
        let (event, _) = event.map_err(|error| reason(&error))?;
        if !matches!(event, Event::DocumentEnd | Event::StreamEnd) {
            return Err("SKILL.md has more than one YAML document in its frontmatter.".into());
        }
    }
    Ok(metadata)
}

/// The lines between the first two lines with `---`, each with `\n` at its end.
fn yaml_of(document: &str) -> Result<String, String> {
    let is_mark = |line: &str| line.trim_end_matches([' ', '\t']) == "---";
    let document = document.strip_prefix('\u{FEFF}').unwrap_or(document);
    let mut rest = Some(document);
    let mut next = || {
        let text = rest?;
        let Some(end) = text.find(['\n', '\r']) else {
            rest = None;
            return Some(text);
        };
        let (line, after) = text.split_at(end);
        rest = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix(['\n', '\r']));
        Some(line)
    };
    if !next().is_some_and(is_mark) {
        return Err("SKILL.md must start with a YAML frontmatter delimiter.".into());
    }
    let mut yaml = String::new();
    while let Some(line) = next() {
        if is_mark(line) {
            return Ok(yaml);
        }
        yaml.push_str(line);
        yaml.push('\n');
    }
    Err("SKILL.md has no closing YAML frontmatter delimiter.".into())
}

struct Reader<'a>(Parser<'a, StrInput<'a>>);

impl<'a> Reader<'a> {
    fn next(&mut self) -> Result<Event<'a>, String> {
        match self.0.next_event() {
            Some(Ok((event, _))) => Ok(event),
            Some(Err(error)) => Err(reason(&error)),
            None => Err("the YAML ends too early".into()),
        }
    }

    /// Everything up to the end of the mapping. `depth` is its own level.
    fn mapping(&mut self, depth: usize) -> Result<JsonMap, String> {
        check_depth(depth)?;
        let mut mapping = JsonMap::new();
        loop {
            let key = match self.next()? {
                Event::MappingEnd => return Ok(mapping),
                Event::Scalar(text, style, anchor, tag) => {
                    refuse_marks(anchor, tag.as_deref())?;
                    let is_merge = style == ScalarStyle::Plain && text == "<<";
                    match scalar(text, style)? {
                        Value::String(key) if !is_merge => key,
                        _ => return Err(NO_KEY.into()),
                    }
                }
                _ => return Err(NO_KEY.into()),
            };
            let event = self.next()?;
            let value = self.value(event, depth)?;
            if mapping.contains_key(&key) {
                return Err(format!("Skill frontmatter contains duplicate key '{key}'."));
            }
            mapping.insert(key, value);
        }
    }

    /// The value that starts with this event. `depth` is the level around it.
    fn value(&mut self, event: Event<'a>, depth: usize) -> Result<Value, String> {
        match event {
            Event::Scalar(text, style, anchor, tag) => {
                refuse_marks(anchor, tag.as_deref())?;
                scalar(text, style)
            }
            Event::MappingStart(anchor, tag) => {
                refuse_marks(anchor, tag.as_deref())?;
                self.mapping(depth + 1).map(Value::Object)
            }
            Event::SequenceStart(anchor, tag) => {
                refuse_marks(anchor, tag.as_deref())?;
                check_depth(depth + 1)?;
                let mut items = Vec::new();
                loop {
                    match self.next()? {
                        Event::SequenceEnd => return Ok(Value::Array(items)),
                        event => items.push(self.value(event, depth + 1)?),
                    }
                }
            }
            Event::Alias(_) => Err("YAML aliases are not supported in skill frontmatter.".into()),
            _ => Err("Skill frontmatter contains an unsupported YAML node.".into()),
        }
    }
}

const NO_KEY: &str = "Skill frontmatter requires string keys and does not support YAML merge keys.";

fn check_depth(depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(too_deep());
    }
    Ok(())
}

fn too_deep() -> String {
    format!("Skill frontmatter exceeds the maximum nesting depth of {MAX_DEPTH}.")
}

/// The parser looks ahead and has its own limit, which is higher. An author must see only one limit.
fn reason(error: &ScanError) -> String {
    let text = error.to_string();
    if text.contains("recursion limit") {
        return too_deep();
    }
    text
}

/// Zero says that there is no anchor.
fn refuse_marks(anchor: usize, tag: Option<&Tag>) -> Result<(), String> {
    if anchor != 0 || tag.is_some() {
        return Err("YAML anchors and tags are not supported in skill frontmatter.".into());
    }
    Ok(())
}

/// Text in quotes or in a block stays text. Without quotes only the words of JSON have another type, so `yes` and `~` are text.
fn scalar(text: Cow<'_, str>, style: ScalarStyle) -> Result<Value, String> {
    if style != ScalarStyle::Plain {
        return Ok(Value::String(text.into_owned()));
    }
    Ok(match text.as_ref() {
        "" | "null" => Value::Null,
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        number if is_number(number) => {
            let number = serde_json::from_str(number);
            Value::Number(number.map_err(|_| "a number is too large".to_owned())?)
        }
        _ => Value::String(text.into_owned()),
    })
}

/// True for the form of a number in JSON.
fn is_number(text: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let text = text.strip_prefix('-').unwrap_or(text);
    let (number, exponent) = match text.split_once(['e', 'E']) {
        Some((number, exponent)) => (number, Some(exponent)),
        None => (text, None),
    };
    let (whole, fraction) = match number.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (number, None),
    };
    digits(whole)
        && (whole == "0" || !whole.starts_with('0'))
        && fraction.is_none_or(digits)
        && exponent.is_none_or(|text| digits(text.strip_prefix(['+', '-']).unwrap_or(text)))
}
