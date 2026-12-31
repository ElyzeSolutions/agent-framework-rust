//! Reads the fields of one part of a definition.

use std::cell::RefCell;

use agent_framework_core::types::{Error, ErrorKind, Result};

use super::{AllowedValues, Place};
use crate::formula::Formula;
use crate::value::{Number, Record, Value};

/// The most unknown fields of one part in a log line.
const MAX_UNKNOWN: usize = 5;

/// A part of a definition that is read from a value.
pub(super) trait Part: Sized {
    fn read(source: Source<'_>) -> Result<Self>;
}

impl<T: Part> Part for Box<T> {
    fn read(source: Source<'_>) -> Result<Self> {
        T::read(source).map(Box::new)
    }
}

/// Reads a whole definition.
pub(super) fn read<T: Part>(value: &Value, allowed: &AllowedValues) -> Result<T> {
    T::read(Source {
        value,
        place: &Place::ROOT,
        name: None,
        allowed,
    })
}

/// One value of a definition and its place.
#[derive(Clone, Copy)]
pub(super) struct Source<'a> {
    value: &'a Value,
    place: &'a Place<'a>,
    /// The key, when the author wrote a map in place of a list.
    name: Option<&'a str>,
    allowed: &'a AllowedValues,
}

impl<'a> Source<'a> {
    /// The fields. The value must be a map.
    pub(super) fn fields(self) -> Result<Fields<'a>> {
        let Value::Record(record) = self.value else {
            return Err(self.wrong("a map"));
        };
        if self.place.is_too_deep() {
            return Err(error(format!(
                "The definition is too deep at {}",
                self.place
            )));
        }
        Ok(Fields {
            source: self,
            record,
            asked: RefCell::default(),
        })
    }

    /// Reads the short form of a part: the value alone stands for a map with this one field. None: the value is a map.
    pub(super) fn short_form<T: Part>(self, field: &str) -> Option<Result<T>> {
        if self.value.as_record().is_some() {
            return None;
        }
        let fields = Value::Record(Record::new().with(field, self.value.clone()));
        Some(T::read(Source {
            value: &fields,
            ..self
        }))
    }

    /// The text, after its formula.
    fn text(self) -> Result<Option<String>> {
        match self.formula().as_ref().unwrap_or(self.value) {
            Value::Blank => Ok(None),
            value @ (Value::Text(_) | Value::Number(_) | Value::Boolean(_)) => {
                Ok(Some(value.to_text().into_owned()))
            }
            _ => Err(self.wrong("a text")),
        }
    }

    /// The value of the formula. None: there is no formula, or it has no value. In the second case the text of the author stays, as in
    /// Python, so that the person sees it in the place where it should have a value.
    fn formula(self) -> Option<Value> {
        let formula = self.value.as_text().and_then(Formula::of)?;
        match formula.and_then(|formula| self.allowed.evaluate(&formula)) {
            Ok(value) => Some(value),
            Err(problem) => {
                let (place, kind) = (self.place, problem.kind());
                // Safe in a log: `place` is a place in the definition.
                tracing::warn!("The formula at {place} has no value ({kind:?}); its text stays");
                None
            }
        }
    }

    /// The value of a field that is no text. Here a formula without a value is an error, because its text cannot stay.
    fn value(self) -> Result<Value> {
        let Some(formula) = self.value.as_text().and_then(Formula::of) else {
            return Ok(self.value.clone());
        };
        formula
            .and_then(|formula| self.allowed.evaluate(&formula))
            .map_err(|problem| {
                let text = format!("The formula at {} has no value: {problem}", self.place);
                error(text).with_source(problem)
            })
    }

    fn number(self) -> Result<Option<Number>> {
        match self.value()? {
            Value::Blank => Ok(None),
            Value::Number(number) => Ok(Some(number)),
            // A variable of the environment is always a text.
            Value::Text(text) => match Number::parse(&text) {
                Some(number) => Ok(Some(number)),
                None => Err(self.wrong("a number")),
            },
            _ => Err(self.wrong("a number")),
        }
    }

    fn boolean(self) -> Result<Option<bool>> {
        match self.value()? {
            Value::Blank => Ok(None),
            Value::Boolean(value) => Ok(Some(value)),
            Value::Text(text) if text.eq_ignore_ascii_case("true") => Ok(Some(true)),
            Value::Text(text) if text.eq_ignore_ascii_case("false") => Ok(Some(false)),
            _ => Err(self.wrong("true or false")),
        }
    }

    fn table(self) -> Result<&'a [Value]> {
        self.value.as_table().ok_or_else(|| self.wrong("a list"))
    }

    /// The error for a value of another kind.
    pub(super) fn wrong(self, wanted: &str) -> Error {
        error(format!("{} must be {wanted}", self.place))
    }
}

fn text(source: Source<'_>) -> Result<Option<String>> {
    source.text()
}

fn number(source: Source<'_>) -> Result<Option<Number>> {
    source.number()
}

fn boolean(source: Source<'_>) -> Result<Option<bool>> {
    source.boolean()
}

/// The fields of one part. It knows which fields the code asked for, so that a wrong name of the author gets into the log.
pub(super) struct Fields<'a> {
    source: Source<'a>,
    record: &'a Record,
    asked: RefCell<Vec<&'static str>>,
}

impl<'a> Fields<'a> {
    /// The value of a field. A blank value is no value.
    pub(super) fn get(&self, name: &'static str) -> Option<&'a Value> {
        self.asked.borrow_mut().push(name);
        self.record.get(name).filter(|value| !value.is_blank())
    }

    /// Runs the reader of one field with its place.
    fn read<T>(
        &self,
        name: &'static str,
        read: impl FnOnce(Source<'_>) -> Result<T>,
    ) -> Result<Option<T>> {
        let Some(value) = self.get(name) else {
            return Ok(None);
        };
        let place = self.source.place.name(name);
        let source = Source {
            value,
            place: &place,
            name: None,
            allowed: self.source.allowed,
        };
        read(source).map(Some)
    }

    /// A text. It can be a formula.
    pub(super) fn text(&self, name: &'static str) -> Result<Option<String>> {
        Ok(self.read(name, text)?.flatten())
    }

    /// The name of the part: its own field, or the key of the map that it is in.
    pub(super) fn name(&self) -> Result<Option<String>> {
        let own = self.text("name")?;
        Ok(own.or_else(|| self.source.name.map(str::to_owned)))
    }

    /// The kind in small letters without `_` and `-`, so that `web_search` and `webSearch` are the same.
    pub(super) fn kind(&self) -> String {
        plain(
            self.get("kind")
                .and_then(Value::as_text)
                .unwrap_or_default(),
        )
    }

    /// A number.
    pub(super) fn number(&self, name: &'static str) -> Result<Option<f64>> {
        let number = self.read(name, number)?.flatten();
        Ok(number.map(Number::as_f64))
    }

    /// A whole number in the limits of its type.
    pub(super) fn whole<T: TryFrom<i64>>(&self, name: &'static str) -> Result<Option<T>> {
        let read = |source: Source<'_>| match source.number()? {
            None => Ok(None),
            Some(number) => number
                .as_i64()
                .and_then(|number| T::try_from(number).ok())
                .map(Some)
                .ok_or_else(|| source.wrong("a whole number in its limits")),
        };
        Ok(self.read(name, read)?.flatten())
    }

    /// True or false.
    pub(super) fn boolean(&self, name: &'static str) -> Result<Option<bool>> {
        Ok(self.read(name, boolean)?.flatten())
    }

    /// A list of texts.
    pub(super) fn texts(&self, name: &'static str) -> Result<Vec<String>> {
        let read = |source: Source<'_>| {
            let mut texts = Vec::new();
            for (index, value) in source.table()?.iter().enumerate() {
                let place = source.place.index(index);
                let source = Source {
                    value,
                    place: &place,
                    ..source
                };
                texts.push(source.text()?.ok_or_else(|| source.wrong("a text"))?);
            }
            Ok(texts)
        };
        Ok(self.read(name, read)?.unwrap_or_default())
    }

    /// A map of any values.
    pub(super) fn record(&self, name: &'static str) -> Result<Option<Record>> {
        self.read(name, |source| match source.value {
            Value::Record(record) => Ok(record.clone()),
            _ => Err(source.wrong("a map")),
        })
    }

    /// A list of any values.
    pub(super) fn values(&self, name: &'static str) -> Result<Vec<Value>> {
        let values = self.read(name, |source| Ok(source.table()?.to_vec()))?;
        Ok(values.unwrap_or_default())
    }

    /// One more part.
    pub(super) fn part<T: Part>(&self, name: &'static str) -> Result<Option<T>> {
        self.read(name, T::read)
    }

    /// Parts as a list, or as a map with the name of each part as the key.
    pub(super) fn parts<T: Part>(&self, name: &'static str) -> Result<Vec<T>> {
        let read = |source: Source<'_>| {
            let one = |place: Place<'_>, name, value| {
                T::read(Source {
                    value,
                    place: &place,
                    name,
                    allowed: source.allowed,
                })
            };
            if let Value::Record(record) = source.value {
                let entries = record.iter();
                return entries
                    .map(|(name, value)| one(source.place.name(name), Some(name), value))
                    .collect();
            }
            let entries = source.table()?.iter().enumerate();
            entries
                .map(|(index, value)| one(source.place.index(index), None, value))
                .collect()
        };
        Ok(self.read(name, read)?.unwrap_or_default())
    }

    /// The fields that the code did not ask for.
    pub(super) fn rest(&self) -> impl Iterator<Item = (&'a str, &'a Value)> {
        let asked = self.asked.borrow().clone();
        self.record
            .iter()
            .filter(move |(name, _)| !asked.contains(name))
    }

    /// Writes the names of unknown fields into the log. They have no effect.
    pub(super) fn finish(self) {
        let unknown: Vec<_> = self
            .rest()
            .map(|(name, _)| self.source.place.name(name).to_string())
            .take(MAX_UNKNOWN)
            .collect();
        if !unknown.is_empty() {
            // Safe in a log: `unknown` has places in the definition.
            tracing::warn!("Fields of the definition that are not known: {unknown:?}");
        }
    }
}

/// A word in small letters without `_` and `-`.
pub(crate) fn plain(word: &str) -> String {
    word.chars()
        .filter(|letter| !matches!(letter, '_' | '-'))
        .map(|letter| letter.to_ascii_lowercase())
        .collect()
}

pub(super) fn error(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
