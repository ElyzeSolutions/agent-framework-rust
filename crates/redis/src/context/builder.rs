//! The settings of a memory.

use agent_framework_core::share;
use std::sync::Arc;

use agent_framework_core::embedding::{Element, EmbeddingClient};
use agent_framework_types::Result;
use tokio::sync::Mutex;

use super::scope::{self, SCOPES, Scope};
use super::vector::{Embedder, element_name};
use super::{Inner, RedisContext, State, TEXT};
use crate::RedisConnection;
use crate::error::wrong;
use crate::index::{
    FieldKind, IndexField, SEPARATOR, Schema, Storage, Tag, VectorIndex, check_connection,
    is_field_name,
};

/// How near two vectors are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Distance {
    /// The angle between them. Right for nearly all models.
    #[default]
    Cosine,
    /// One minus the dot product.
    InnerProduct,
    /// The straight way between them, squared.
    Euclidean,
}

/// Collects the settings of a [`RedisContext`].
#[must_use]
pub struct RedisContextBuilder {
    connection: RedisConnection,
    id: String,
    index: String,
    prefix: String,
    prompt: String,
    scope: Scope,
    embedder: Option<Embedder>,
    element: Element,
    distance: Distance,
    is_flat: bool,
    vector_weight: f64,
    top: usize,
    makes_new: bool,
}

impl RedisContextBuilder {
    pub(super) fn new(connection: RedisConnection) -> Self {
        Self {
            connection,
            id: "redis".to_owned(),
            index: "context".to_owned(),
            prefix: "context".to_owned(),
            prompt: "## Memories\nConsider the following memories when answering user questions:"
                .to_owned(),
            scope: Scope::default(),
            embedder: None,
            element: Element::Float32,
            distance: Distance::default(),
            is_flat: false,
            vector_weight: 0.7,
            top: 10,
            makes_new: false,
        }
    }

    /// Sets the id of the provider. Without it: `redis`.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// Sets the text before the memories.
    pub fn prompt(mut self, text: impl Into<String>) -> Self {
        self.prompt = text.into();
        self
    }

    /// Sets the name of the index. Without it: `context`.
    pub fn index_name(mut self, name: impl Into<String>) -> Self {
        self.index = name.into();
        self
    }

    /// Sets what the keys of the memories start with. Without it: `context`. Each index needs its own one.
    pub fn key_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = prefix.into();
        self
    }

    /// Uses only memories of this application.
    pub fn application_id(mut self, id: impl Into<String>) -> Self {
        self.scope.application_id = Some(id.into());
        self
    }

    /// Uses only memories of this agent.
    pub fn agent_id(mut self, id: impl Into<String>) -> Self {
        self.scope.agent_id = Some(id.into());
        self
    }

    /// Uses only memories of this person.
    pub fn user_id(mut self, id: impl Into<String>) -> Self {
        self.scope.user_id = Some(id.into());
        self
    }

    /// Also searches for the meaning. The client makes vectors with so many dimensions, and they are in this field of a memory.
    pub fn embedder(
        mut self,
        field: impl Into<String>,
        dimensions: usize,
        client: impl EmbeddingClient + 'static,
    ) -> Self {
        self.embedder = Some(Embedder {
            field: field.into(),
            dimensions,
            client: share(client, |it| it),
        });
        self
    }

    /// Sets the type of the numbers in the server: 16, 32 or 64 bit floats, or `bfloat16`. Without it: 32 bit floats.
    pub fn element(mut self, element: Element) -> Self {
        self.element = element;
        self
    }

    /// Sets how near two vectors are. Without it: the angle.
    pub fn distance(mut self, distance: Distance) -> Self {
        self.distance = distance;
        self
    }

    /// Compares each vector. Without it the server uses a graph, which is faster and loses a small part.
    pub fn flat(mut self) -> Self {
        self.is_flat = true;
        self
    }

    /// Sets how much the meaning counts, between 0 and 1. The words have the rest. Without it: 0.7.
    pub fn vector_weight(mut self, weight: f64) -> Self {
        self.vector_weight = weight;
        self
    }

    /// Sets the most memories for one run. Without it: 10.
    pub fn top(mut self, count: usize) -> Self {
        self.top = count;
        self
    }

    /// Makes the index new with the first run. The memories stay. An index with other fields is still an error.
    pub fn overwrite_index(mut self) -> Self {
        self.makes_new = true;
        self
    }

    fn vector_index(&self, embedder: &Embedder) -> Result<VectorIndex> {
        if !is_field_name(&embedder.field) || is_taken(&embedder.field) {
            return wrong(
                "The field for the vectors must be an ASCII identifier with up to 128 letters that no other field has.",
            );
        }
        if embedder.dimensions == 0 {
            return wrong("A vector needs at least one dimension.");
        }
        let Some(element) = element_name(&self.element) else {
            return wrong(format!(
                "Redis has no vectors of the type '{}'. Use float16, bfloat16, float32 or float64.",
                self.element
            ));
        };
        Ok(VectorIndex {
            algorithm: if self.is_flat { "FLAT" } else { "HNSW" },
            element,
            dimensions: embedder.dimensions,
            metric: match self.distance {
                Distance::Cosine => "COSINE",
                Distance::InnerProduct => "IP",
                Distance::Euclidean => "L2",
            },
        })
    }

    /// Makes the provider. It makes no request: the first run makes the index.
    ///
    /// # Errors
    ///
    /// Application, agent and user are all missing, or a setting is not possible.
    pub fn build(self) -> Result<RedisContext> {
        check_connection(&self.connection)?;
        let parts = self.scope.parts();
        if parts.is_empty() {
            return wrong(
                "At least one of the filters: agent_id, user_id, or application_id is required.",
            );
        }
        for (name, value) in parts {
            if value.is_empty() {
                return wrong(format!("The {name} must not be empty."));
            }
        }
        if self.index.is_empty() || self.prefix.trim_matches(':').is_empty() {
            return wrong("The memories need a name for the index and a prefix for their keys.");
        }
        if self.top == 0 {
            return wrong("The number of memories must be greater than 0.");
        }
        if !(0.0..=1.0).contains(&self.vector_weight) {
            return wrong("The vector_weight must be between 0 and 1.");
        }
        let mut fields = fields();
        let embedder = match &self.embedder {
            Some(embedder) => {
                let index = self.vector_index(embedder)?;
                fields.push(IndexField {
                    name: embedder.field.clone(),
                    path: embedder.field.clone(),
                    kind: FieldKind::Vector(index.clone()),
                });
                Some((embedder.clone(), index))
            }
            None => None,
        };
        let schema = Schema {
            storage: Storage::Hash,
            prefix: self.prefix,
            fields,
        };
        Ok(RedisContext(Arc::new(Inner {
            id: self.id,
            prompt: self.prompt,
            connection: self.connection,
            index: self.index,
            schema: schema.sorted(),
            scope: self.scope,
            embedder,
            top: self.top,
            vector_weight: self.vector_weight,
            state: Mutex::new(State {
                is_ready: false,
                makes_new: self.makes_new,
            }),
        })))
    }
}

/// True for a field that a memory has already.
fn is_taken(name: &str) -> bool {
    SCOPES.contains(&name) || fields().iter().any(|field| field.name == name)
}

/// The fields of each index, without the one for the vectors.
fn fields() -> Vec<IndexField> {
    let field = |name: String, kind| IndexField {
        path: name.clone(),
        name,
        kind,
    };
    let tag = |separator: &str, is_exact| {
        FieldKind::Tag(Tag {
            separator: separator.to_owned(),
            is_exact,
            finds_nothing: false,
            is_sortable: false,
        })
    };
    let plain = ["role", "mime_type", "message_id", "author_name"];
    let plain = plain.map(|name| field(name.to_owned(), tag(",", false)));
    let scopes = SCOPES.map(|name| field(scope::field(name), tag(SEPARATOR, true)));
    let text = field(TEXT.to_owned(), FieldKind::Text);
    plain.into_iter().chain([text]).chain(scopes).collect()
}
