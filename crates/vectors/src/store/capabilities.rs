//! What a store can do.

use std::fmt::Display;

use agent_framework_types::{Error, ErrorKind, Result};

use super::SearchMode;
use crate::definition::{Definition, Element, FieldType, IndexKind, Metric};

/// What a store can do. The framework checks each definition and each search against it.
///
/// A list that the store does not set means "no check here": then the store must check it itself.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Capabilities {
    /// The name of the store, for messages.
    pub store: &'static str,
    /// The kinds of search.
    pub search_modes: Vec<SearchMode>,
    /// The types of a key.
    pub key_types: Option<Vec<FieldType>>,
    /// The kinds of number in a vector.
    pub elements: Option<Vec<Element>>,
    /// The kinds of index.
    pub index_kinds: Option<Vec<IndexKind>>,
    /// The metrics.
    pub metrics: Option<Vec<Metric>>,
    /// The key types for which the store can make a key.
    pub auto_key_types: Vec<FieldType>,
}

impl Capabilities {
    /// A store with this name that can do vector search. All other lists are open.
    #[must_use]
    pub fn new(store: &'static str) -> Self {
        Self {
            store,
            search_modes: vec![SearchMode::Vector],
            key_types: None,
            elements: None,
            index_kinds: None,
            metrics: None,
            auto_key_types: Vec::new(),
        }
    }

    /// Sets the kinds of search.
    #[must_use]
    pub fn search_modes(mut self, modes: impl Into<Vec<SearchMode>>) -> Self {
        self.search_modes = modes.into();
        self
    }

    /// Sets the types of a key.
    #[must_use]
    pub fn key_types(mut self, types: impl Into<Vec<FieldType>>) -> Self {
        self.key_types = Some(types.into());
        self
    }

    /// Sets the kinds of number in a vector.
    #[must_use]
    pub fn elements(mut self, elements: impl Into<Vec<Element>>) -> Self {
        self.elements = Some(elements.into());
        self
    }

    /// Sets the kinds of index.
    #[must_use]
    pub fn index_kinds(mut self, kinds: impl Into<Vec<IndexKind>>) -> Self {
        self.index_kinds = Some(kinds.into());
        self
    }

    /// Sets the metrics.
    #[must_use]
    pub fn metrics(mut self, metrics: impl Into<Vec<Metric>>) -> Self {
        self.metrics = Some(metrics.into());
        self
    }

    /// Sets the key types for which the store can make a key.
    #[must_use]
    pub fn auto_key_types(mut self, types: impl Into<Vec<FieldType>>) -> Self {
        self.auto_key_types = types.into();
        self
    }

    /// Checks a definition. A store calls it when it opens a collection.
    ///
    /// # Errors
    ///
    /// The definition needs something that the store does not have.
    pub fn check(&self, definition: &Definition) -> Result<()> {
        let key_type = definition.key_type();
        // A key without a type fits: the store takes its own one.
        if *key_type != FieldType::Json {
            check_list(
                self.key_types.as_ref(),
                key_type,
                "Key field type",
                ErrorKind::InvalidValue,
            )?;
        }
        if definition.key().is_auto_generated()
            && *key_type != FieldType::Json
            && !self.auto_key_types.contains(key_type)
        {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!(
                    "{} cannot generate keys of the type '{key_type}'.",
                    self.store
                ),
            ));
        }
        for (field, vector) in definition.vectors() {
            let name = field.name();
            let part = |what: &str| format!("Vector field '{name}' {what}");
            check_list(
                self.elements.as_ref(),
                &vector.element,
                &part("type"),
                ErrorKind::InvalidValue,
            )?;
            let unsupported = ErrorKind::Unsupported;
            check_list(
                self.index_kinds.as_ref(),
                &vector.index,
                &part("index kind"),
                unsupported,
            )?;
            check_list(
                self.metrics.as_ref(),
                &vector.metric,
                &part("metric"),
                unsupported,
            )?;
        }
        Ok(())
    }

    pub(crate) fn check_mode(&self, mode: SearchMode) -> Result<()> {
        if self.search_modes.contains(&mode) {
            return Ok(());
        }
        Err(Error::new(
            ErrorKind::Unsupported,
            format!("Search type '{mode}' is not supported by {}.", self.store),
        ))
    }
}

fn check_list<T: PartialEq + Display>(
    known: Option<&Vec<T>>,
    value: &T,
    what: &str,
    kind: ErrorKind,
) -> Result<()> {
    let Some(known) = known else {
        return Ok(());
    };
    if known.contains(value) {
        return Ok(());
    }
    let known: Vec<_> = known.iter().map(T::to_string).collect();
    Err(Error::new(
        kind,
        format!("{what} must be one of {}; got '{value}'.", known.join(", ")),
    ))
}
