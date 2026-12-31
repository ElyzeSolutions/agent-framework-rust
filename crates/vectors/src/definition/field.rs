//! One field of a record.

use agent_framework_core::share;
use std::fmt;
use std::sync::Arc;

use agent_framework_types::JsonMap;
use serde_json::Value;

use super::{Element, FieldType, IndexKind, Metric};
use crate::embedding::EmbeddingClient;

/// One field of a record: its key, a value, or a vector.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub(crate) name: String,
    pub(crate) storage_name: Option<String>,
    pub(crate) kind: FieldKind,
    pub(crate) provider_options: JsonMap,
    /// An option that this kind of field does not have. [`Definition::new`](super::Definition::new) gives it as an error.
    pub(super) misplaced: Option<&'static str>,
}

/// What a field is for.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum FieldKind {
    /// The key of the record.
    Key {
        /// Its type.
        ty: FieldType,
        /// The store makes the key of a record that has none.
        auto_generated: bool,
    },
    /// A value.
    Data {
        /// Its type.
        ty: FieldType,
        /// Filters use this field, so it needs an index.
        indexed: bool,
        /// Keyword search reads this field.
        full_text_indexed: bool,
    },
    /// A vector.
    Vector(VectorField),
}

/// The settings of a vector field.
#[derive(Clone)]
#[non_exhaustive]
pub struct VectorField {
    /// The number of dimensions.
    pub dimensions: usize,
    /// The kind of number.
    pub element: Element,
    /// How the store finds near vectors.
    pub index: IndexKind,
    /// How the store compares two vectors.
    pub metric: Metric,
    /// The client that makes the vectors of this field. Without it the one of the collection does it.
    pub embedder: Option<Arc<dyn EmbeddingClient>>,
}

impl fmt::Debug for VectorField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VectorField")
            .field("dimensions", &self.dimensions)
            .field("element", &self.element)
            .field("index", &self.index)
            .field("metric", &self.metric)
            .field("embedder", &self.embedder.is_some())
            .finish()
    }
}

/// Two fields are equal when a store keeps them in the same way. The embedding client does not count.
impl PartialEq for VectorField {
    fn eq(&self, other: &Self) -> bool {
        self.dimensions == other.dimensions
            && self.element == other.element
            && self.index == other.index
            && self.metric == other.metric
    }
}

const ONLY_DATA: &str = "Only data fields can have a data index.";

impl Field {
    fn new(name: impl Into<String>, kind: FieldKind) -> Self {
        Self {
            name: name.into(),
            storage_name: None,
            kind,
            provider_options: JsonMap::new(),
            misplaced: None,
        }
    }

    /// The key. A definition has exactly one.
    pub fn key(name: impl Into<String>, ty: FieldType) -> Self {
        let auto_generated = false;
        Self::new(name, FieldKind::Key { ty, auto_generated })
    }

    /// A value.
    pub fn data(name: impl Into<String>, ty: FieldType) -> Self {
        let kind = FieldKind::Data {
            ty,
            indexed: false,
            full_text_indexed: false,
        };
        Self::new(name, kind)
    }

    /// A vector of 32 bit floats.
    pub fn vector(name: impl Into<String>, dimensions: usize) -> Self {
        let kind = FieldKind::Vector(VectorField {
            dimensions,
            element: Element::Float32,
            index: IndexKind::Default,
            metric: Metric::Default,
            embedder: None,
        });
        Self::new(name, kind)
    }

    /// The name in the store, when it is not the one in the record.
    #[must_use]
    pub fn stored_as(mut self, storage_name: impl Into<String>) -> Self {
        self.storage_name = Some(storage_name.into());
        self
    }

    /// An option for one store. Its name starts with the name of the store: `postgres.m`.
    #[must_use]
    pub fn provider_option(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.provider_options.insert(name.into(), value.into());
        self
    }

    /// The store makes the key of a record that has none. Only for the key.
    #[must_use]
    pub fn auto_generated(mut self) -> Self {
        if let FieldKind::Key { auto_generated, .. } = &mut self.kind {
            *auto_generated = true;
        } else {
            self.misplaced = Some("Only key fields can be auto-generated.");
        }
        self
    }

    /// Filters use this field, so it needs an index. Only for data.
    #[must_use]
    pub fn indexed(mut self) -> Self {
        if let FieldKind::Data { indexed, .. } = &mut self.kind {
            *indexed = true;
        } else {
            self.misplaced = Some(ONLY_DATA);
        }
        self
    }

    /// Keyword search reads this field. Only for data.
    #[must_use]
    pub fn full_text_indexed(mut self) -> Self {
        if let FieldKind::Data {
            full_text_indexed, ..
        } = &mut self.kind
        {
            *full_text_indexed = true;
        } else {
            self.misplaced = Some(ONLY_DATA);
        }
        self
    }

    /// The kind of number. Only for a vector.
    #[must_use]
    pub fn element(self, element: Element) -> Self {
        self.change_vector(|vector| vector.element = element)
    }

    /// How the store finds near vectors. Only for a vector.
    #[must_use]
    pub fn index(self, index: IndexKind) -> Self {
        self.change_vector(|vector| vector.index = index)
    }

    /// How the store compares two vectors. Only for a vector.
    #[must_use]
    pub fn metric(self, metric: Metric) -> Self {
        self.change_vector(|vector| vector.metric = metric)
    }

    /// The client that makes the vectors of this field. Only for a vector.
    #[must_use]
    pub fn embedder(self, client: impl EmbeddingClient + 'static) -> Self {
        self.change_vector(|vector| vector.embedder = Some(share(client, |it| it)))
    }

    fn change_vector(mut self, change: impl FnOnce(&mut VectorField)) -> Self {
        if let FieldKind::Vector(vector) = &mut self.kind {
            change(vector);
        } else {
            self.misplaced = Some("Vector-only options can only be set on vector fields.");
        }
        self
    }

    /// The name in the record.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The name in the store.
    #[must_use]
    pub fn storage_name(&self) -> &str {
        self.storage_name.as_deref().unwrap_or(&self.name)
    }

    /// What the field is for.
    #[must_use]
    pub fn kind(&self) -> &FieldKind {
        &self.kind
    }

    /// The type of a key or data field.
    #[must_use]
    pub fn ty(&self) -> Option<&FieldType> {
        match &self.kind {
            FieldKind::Key { ty, .. } | FieldKind::Data { ty, .. } => Some(ty),
            FieldKind::Vector(_) => None,
        }
    }

    /// The settings of a vector field.
    #[must_use]
    pub fn as_vector(&self) -> Option<&VectorField> {
        match &self.kind {
            FieldKind::Vector(vector) => Some(vector),
            _ => None,
        }
    }

    /// True when this is the key.
    #[must_use]
    pub fn is_key(&self) -> bool {
        matches!(self.kind, FieldKind::Key { .. })
    }

    /// True when the store makes a missing key.
    #[must_use]
    pub fn is_auto_generated(&self) -> bool {
        matches!(
            self.kind,
            FieldKind::Key {
                auto_generated: true,
                ..
            }
        )
    }

    /// True when filters use this field.
    #[must_use]
    pub fn is_indexed(&self) -> bool {
        matches!(self.kind, FieldKind::Data { indexed: true, .. })
    }

    /// True when keyword search reads this field.
    #[must_use]
    pub fn is_full_text_indexed(&self) -> bool {
        matches!(
            self.kind,
            FieldKind::Data {
                full_text_indexed: true,
                ..
            }
        )
    }

    /// The options for one store.
    #[must_use]
    pub fn provider_options(&self) -> &JsonMap {
        &self.provider_options
    }
}
