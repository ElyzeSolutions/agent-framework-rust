//! The definition and the records of the tests.

use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::embedding::{Embedding, EmbeddingClient, EmbeddingOptions, Embeddings};
use agent_framework_postgres::PostgresStore;
use agent_framework_sql::testing::FakeDatabase;
use agent_framework_types::{Content, JsonMap, Result};
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, IndexKind, Metric,
};
use serde_json::{Value, json};

/// What a test changes in the definition.
#[derive(Clone)]
pub struct Shape {
    pub key: FieldType,
    pub generated: bool,
    pub dimensions: usize,
    pub element: Element,
    pub index: IndexKind,
    pub metric: Metric,
    pub options: Vec<(&'static str, Value)>,
    pub second_vector: bool,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            key: FieldType::Text,
            generated: false,
            dimensions: 3,
            element: Element::Float32,
            index: IndexKind::Flat,
            metric: Metric::Default,
            options: Vec::new(),
            second_vector: false,
        }
    }
}

impl Shape {
    pub fn definition(self) -> Definition {
        let mut key = Field::key("id", self.key).stored_as("record_id");
        if self.generated {
            key = key.auto_generated();
        }
        let mut vector = Field::vector("embedding", self.dimensions)
            .stored_as("dense vector")
            .element(self.element)
            .index(self.index)
            .metric(self.metric);
        for (name, value) in self.options {
            vector = vector.provider_option(name, value);
        }
        let mut fields = vec![
            key,
            Field::data("text", FieldType::Text)
                .stored_as("body \"text\"")
                .indexed(),
            Field::data("number", FieldType::Integer),
            Field::data("flag", FieldType::Bool),
            Field::data("tags", FieldType::list_of(FieldType::Json)),
            vector,
        ];
        if self.second_vector {
            fields.push(Field::vector("secondary", self.dimensions).stored_as("other_vector"));
        }
        Definition::new(fields).unwrap().named("documents")
    }
}

/// A record. `null` as the key leaves it out.
pub fn record(id: impl Into<Value>, changes: Value) -> Value {
    let mut record = json!({
        "id": id.into(),
        "text": "literal 100%_!\\",
        "number": 1,
        "flag": true,
        "tags": [true, 2, null, "tag"],
        "embedding": [1.0, 0.0, 0.0],
    });
    record.as_object_mut().unwrap().extend(object(changes));
    record
}

pub fn object(value: Value) -> JsonMap {
    let Value::Object(map) = value else {
        panic!("{value} is not an object");
    };
    map
}

pub fn store(database: &FakeDatabase) -> PostgresStore {
    let builder = PostgresStore::builder().database(Arc::new(database.clone()));
    builder.build().unwrap()
}

pub fn documents(database: &FakeDatabase, shape: Shape) -> Collection<Value> {
    Collection::open(&store(database), None, shape.definition()).unwrap()
}

/// Gives each text the vector `[0, 1, 0]`, and keeps the texts of each call.
#[derive(Clone, Default)]
pub struct Embedder(pub Arc<Mutex<Vec<Vec<String>>>>);

impl EmbeddingClient for Embedder {
    fn embed<'a>(
        &'a self,
        inputs: &'a [Content],
        _: &'a EmbeddingOptions,
    ) -> BoxFuture<'a, Result<Embeddings>> {
        let texts = inputs
            .iter()
            .map(|input| input.as_text().unwrap().to_owned());
        self.0.lock().unwrap().push(texts.collect());
        let answers = inputs.iter().map(|_| Embedding::new([0.0_f32, 1.0, 0.0]));
        Box::pin(std::future::ready(Ok(answers.collect())))
    }
}
