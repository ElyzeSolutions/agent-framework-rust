//! What the records of a collection look like.

mod field;
mod field_type;
mod names;

use std::collections::HashSet;

use agent_framework_types::{Error, ErrorKind, Result};

pub use agent_framework_core::embedding::Element;
pub use field::{Field, FieldKind, VectorField};
pub use field_type::FieldType;
pub use names::{IndexKind, Metric};

/// The fields of the records of a collection. A program writes it next to its record type.
///
/// ```
/// use agent_framework_vectors::{Definition, Field, FieldType, Metric};
///
/// #[derive(serde::Serialize, serde::Deserialize)]
/// struct Note {
///     id: String,
///     text: String,
///     embedding: Option<Vec<f32>>,
/// }
///
/// let notes = Definition::new([
///     Field::key("id", FieldType::Text),
///     Field::data("text", FieldType::Text).full_text_indexed(),
///     Field::vector("embedding", 1536).metric(Metric::CosineSimilarity),
/// ])?;
/// # Ok::<(), agent_framework_types::Error>(())
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    fields: Vec<Field>,
    /// The place of the key in `fields`. The constructor checks that there is one.
    key: usize,
    collection_name: Option<String>,
}

impl Definition {
    /// Checks the fields. A mistake is found here and not at the first record.
    ///
    /// # Errors
    ///
    /// The fields have no key or two of them, a name is empty or there twice, a vector has no dimensions, or a
    /// field has an option of another kind of field.
    pub fn new(fields: impl IntoIterator<Item = Field>) -> Result<Self> {
        let fields: Vec<_> = fields.into_iter().collect();
        let wrong = |text: &str| Err(Error::new(ErrorKind::InvalidValue, text));
        if fields.is_empty() {
            return wrong("A vector store definition must contain at least one field.");
        }
        if fields.iter().any(|field| field.name.is_empty()) {
            return wrong("Vector store field names must not be empty.");
        }
        if let Some(text) = fields.iter().find_map(|field| field.misplaced) {
            return wrong(text);
        }
        let names: HashSet<_> = fields.iter().map(Field::name).collect();
        if names.len() != fields.len() {
            return wrong("Vector store field names must be unique.");
        }
        let storage_names: HashSet<_> = fields.iter().map(Field::storage_name).collect();
        if storage_names.len() != fields.len() {
            return wrong("Vector store field storage names must be unique.");
        }
        let hides_other = |field: &Field| {
            field.storage_name() != field.name && names.contains(field.storage_name())
        };
        if fields.iter().any(hides_other) {
            return wrong(
                "A vector store field storage name cannot match another field's model name.",
            );
        }
        let mut keys = fields
            .iter()
            .enumerate()
            .filter(|(_, field)| field.is_key());
        let (Some((key, _)), None) = (keys.next(), keys.next()) else {
            return wrong("A vector store definition must contain exactly one key field.");
        };
        let vectors = fields.iter().filter_map(Field::as_vector);
        if vectors.into_iter().any(|vector| vector.dimensions == 0) {
            return wrong("Vector fields must specify a positive number of dimensions.");
        }
        Ok(Self {
            fields,
            key,
            collection_name: None,
        })
    }

    /// The name of the collection, when the program does not give one.
    #[must_use]
    pub fn named(mut self, collection_name: impl Into<String>) -> Self {
        self.collection_name = Some(collection_name.into());
        self
    }

    /// The name of the collection, when the definition has one.
    #[must_use]
    pub fn collection_name(&self) -> Option<&str> {
        self.collection_name.as_deref()
    }

    /// All fields, in the order of the program.
    #[must_use]
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// The key.
    #[must_use]
    #[expect(
        clippy::indexing_slicing,
        reason = "the constructor found the key at this place, and the fields never change"
    )]
    pub fn key(&self) -> &Field {
        &self.fields[self.key]
    }

    /// The type of the key.
    #[must_use]
    pub fn key_type(&self) -> &FieldType {
        self.key().ty().unwrap_or(&FieldType::Json)
    }

    /// The data fields.
    pub fn data(&self) -> impl Iterator<Item = &Field> {
        let is_data = |field: &&Field| matches!(field.kind, FieldKind::Data { .. });
        self.fields.iter().filter(is_data)
    }

    /// The vector fields, each with its settings.
    pub fn vectors(&self) -> impl Iterator<Item = (&Field, &VectorField)> {
        self.fields
            .iter()
            .filter_map(|field| Some((field, field.as_vector()?)))
    }

    /// Finds a field by its name in the record, or else by its name in the store.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&Field> {
        let by_name = self.fields.iter().find(|field| field.name == name);
        by_name.or_else(|| {
            self.fields
                .iter()
                .find(|field| field.storage_name() == name)
        })
    }

    /// Finds a vector field in the same way. Without a name it is the first one.
    #[must_use]
    pub fn vector(&self, name: Option<&str>) -> Option<(&Field, &VectorField)> {
        let Some(name) = name else {
            return self.vectors().next();
        };
        let field = self.field(name)?;
        Some((field, field.as_vector()?))
    }
}
