//! Reads the fields of an action.

use agent_framework_core::types::{Error, ErrorKind, Result};

use super::term::{Prose, Term};
use crate::state;
use crate::value::{Record, Value};

/// The fields of one action. Each error names the action and the field.
#[derive(Clone, Copy)]
pub(crate) struct Fields<'f> {
    pub(crate) id: &'f str,
    pub(crate) kind: &'f str,
    pub(crate) record: &'f Record,
}

impl<'f> Fields<'f> {
    /// The value of a field. A blank one is not there.
    pub(crate) fn get(&self, name: &str) -> Option<&'f Value> {
        self.record.get(name).filter(|value| !value.is_blank())
    }

    /// The first of these fields that is there.
    pub(crate) fn first(&self, names: &[&'static str]) -> Option<(&'static str, &'f Value)> {
        let mut found = names
            .iter()
            .filter_map(|name| Some((*name, self.get(name)?)));
        found.next()
    }

    /// The fields of a record inside of the action.
    pub(crate) fn inner(&self, name: &str) -> Option<Self> {
        let record = self.get(name)?.as_record()?;
        Some(Self { record, ..*self })
    }

    /// A plain text.
    pub(crate) fn text(&self, name: &str) -> Option<&'f str> {
        self.get(name)?.as_text()
    }

    pub(crate) fn error(&self, text: impl std::fmt::Display) -> Error {
        let Self { id, kind, .. } = self;
        let text = format!("Action '{id}' ({kind}): {text}");
        Error::new(ErrorKind::WorkflowValidation, text)
    }

    fn about(&self, name: &str) -> impl Fn(Error) -> Error {
        let Self { id, kind, .. } = self;
        let place = format!("Action '{id}' ({kind}), field '{name}'");
        move |error| Error::new(ErrorKind::WorkflowValidation, format!("{place}: {error}"))
    }

    /// A value with formulas.
    pub(crate) fn term(&self, name: &str) -> Result<Option<Term>> {
        let term = self.get(name).map(Term::read).transpose();
        term.map_err(self.about(name))
    }

    /// A value with formulas. Without the field it is blank.
    pub(crate) fn term_or_blank(&self, name: &str) -> Result<Term> {
        Ok(self.term(name)?.unwrap_or(Term::Fixed(Value::Blank)))
    }

    /// A text for a person from the first of these fields.
    pub(crate) fn prose(&self, names: &[&'static str]) -> Result<Option<Prose>> {
        let Some((name, value)) = self.first(names) else {
            return Ok(None);
        };
        Prose::read(value).map(Some).map_err(self.about(name))
    }

    /// The variable that a field names: a text, or a record with `path`.
    pub(crate) fn variable(&self, name: &str) -> Result<Option<String>> {
        let Some(value) = self.get(name) else {
            return Ok(None);
        };
        let path = value.get("path").unwrap_or(value).as_text();
        let path = path.ok_or_else(|| {
            self.error(format!("the field '{name}' must be the path of a variable"))
        })?;
        state::check_writable(path).map_err(self.about(name))?;
        Ok(Some(path.to_owned()))
    }

    /// The same for a result: a name without a dot is a variable of `Local`.
    pub(crate) fn short_variable(&self, name: &str) -> Result<Option<String>> {
        match self.text(name) {
            Some(path) if !path.contains('.') => {
                let path = format!("Local.{path}");
                state::check_writable(&path).map_err(self.about(name))?;
                Ok(Some(path))
            }
            _ => self.variable(name),
        }
    }

    /// The variable of the first of these fields that is there.
    ///
    /// # Errors
    ///
    /// None is there, or it cannot be written.
    pub(crate) fn target(&self, names: &[&'static str]) -> Result<String> {
        let path = self.first(names).map(|(name, _)| self.variable(name));
        path.transpose()?.flatten().ok_or_else(|| {
            let name = names.first().copied().unwrap_or("variable");
            self.error(format!("the field '{name}' must name a variable"))
        })
    }
}
