//! Makes the vectors of records.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_types::{Content, Error, ErrorKind, Result};
use serde_json::Value;

use super::codec::{Encoded, VectorSource, encode, read_vector};
use super::{Collection, EmbeddingChoice, Generate, Record, UpsertOptions};
use crate::definition::{Definition, Field, VectorField};
use crate::embedding::{EmbeddingClient, EmbeddingOptions};
use crate::store::StoredRecord;
use crate::vector::Vector;

fn wrong(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}

/// The work for one vector field. All of it is checked before the first call of a client.
struct Job<'a> {
    field: &'a Field,
    client: Arc<dyn EmbeddingClient>,
    options: EmbeddingOptions,
    inputs: Vec<Content>,
}

impl<T: Record> Collection<T> {
    /// The records in the form for the store, with their vectors.
    pub(crate) async fn to_stored(
        &self,
        records: &[T],
        options: &UpsertOptions,
    ) -> Result<Vec<StoredRecord>> {
        let definition = self.definition();
        let encoded = records.iter().map(|record| encode(record, definition));
        let mut encoded: Vec<_> = encoded.collect::<Result<_>>()?;
        let jobs = self.plan(&encoded, options)?;
        for job in jobs {
            let vectors = run(&job).await?;
            for (record, vector) in encoded.iter_mut().zip(vectors) {
                let name = job.field.storage_name().to_owned();
                record.vectors.insert(name, VectorSource::Client(vector));
            }
        }
        let records = encoded.into_iter().enumerate();
        records
            .map(|(index, record)| finish(record, index, definition))
            .collect()
    }

    fn plan(&self, records: &[Encoded], options: &UpsertOptions) -> Result<Vec<Job<'_>>> {
        let definition = self.definition();
        let fields = chosen_fields(definition, &options.generate)?;
        match &options.embedding {
            EmbeddingChoice::Default => {}
            _ if fields.is_empty() => {
                return Err(wrong(
                    "Embedding options require records and generated vector fields.",
                ));
            }
            EmbeddingChoice::All(_) => {}
            EmbeddingChoice::ByField(by_field) => {
                let is_known = |name: &String| fields.iter().any(|(field, _)| field.name() == name);
                let unknown: Vec<_> = by_field
                    .keys()
                    .filter(|name| !is_known(name))
                    .cloned()
                    .collect();
                if !unknown.is_empty() {
                    return Err(wrong(format!(
                        "Embedding options provided for non-generated vector field(s): {}.",
                        unknown.join(", ")
                    )));
                }
            }
        }
        let jobs = fields.into_iter().map(|(field, settings)| {
            let name = field.name();
            let client = self.embedder_of(settings).ok_or_else(|| {
                wrong(format!(
                    "Vector field '{name}' has no embedding generator. Use Generate::None to preserve supplied vector values."
                ))
            })?;
            let given = match &options.embedding {
                EmbeddingChoice::Default => None,
                EmbeddingChoice::All(options) => Some(options),
                EmbeddingChoice::ByField(fields) => fields.get(name),
            };
            let options = options_for(field, settings, given)?;
            let inputs = records.iter().map(|record| {
                let value = match record.vectors.get(field.storage_name()) {
                    Some(VectorSource::Record(value)) => value,
                    _ => &Value::Null,
                };
                to_input(name, value)
            });
            Ok(Job {
                inputs: inputs.collect::<Result<_>>()?,
                field,
                client,
                options,
            })
        });
        jobs.collect()
    }

    pub(super) fn embedder_of(&self, settings: &VectorField) -> Option<Arc<dyn EmbeddingClient>> {
        settings.embedder.clone().or_else(|| self.embedder.clone())
    }
}

fn chosen_fields<'a>(
    definition: &'a Definition,
    generate: &Generate,
) -> Result<Vec<(&'a Field, &'a VectorField)>> {
    let names = match generate {
        Generate::All => return Ok(definition.vectors().collect()),
        Generate::None => return Ok(Vec::new()),
        Generate::Only(names) => names,
    };
    if names.iter().collect::<HashSet<_>>().len() != names.len() {
        return Err(wrong("generate_vectors field names must be unique."));
    }
    let is_known = |name: &&String| {
        definition
            .vectors()
            .any(|(field, _)| field.name() == **name)
    };
    let unknown: Vec<_> = names
        .iter()
        .filter(|name| !is_known(name))
        .cloned()
        .collect();
    if !unknown.is_empty() {
        return Err(wrong(format!(
            "Unknown vector field(s) in generate_vectors: {}.",
            unknown.join(", ")
        )));
    }
    let chosen =
        |(field, _): &(&Field, &VectorField)| names.iter().any(|name| name == field.name());
    Ok(definition.vectors().filter(chosen).collect())
}

/// The options for one field. The number of dimensions is a matter of the definition: another one would make vectors that do not fit.
pub(super) fn options_for(
    field: &Field,
    settings: &VectorField,
    given: Option<&EmbeddingOptions>,
) -> Result<EmbeddingOptions> {
    let dimensions = settings.dimensions;
    let options = given.cloned().unwrap_or_default();
    if options.dimensions.is_some_and(|given| given != dimensions) {
        return Err(wrong(format!(
            "The dimensions in the embedding options for vector field '{}' must match its declared dimensions ({dimensions}).",
            field.name()
        )));
    }
    Ok(options.dimensions(dimensions))
}

/// The text or the content that a vector field holds before it has its vector.
fn to_input(name: &str, value: &Value) -> Result<Content> {
    match value {
        Value::String(text) => Ok(Content::text(text)),
        Value::Null => Err(wrong(format!(
            "Vector field '{name}' cannot be embedded because at least one value is missing."
        ))),
        Value::Object(_) => serde_json::from_value(value.clone()).map_err(|error| {
            wrong(format!(
                "Vector field '{name}' holds an object that is not a content."
            ))
            .with_source(error)
        }),
        _ => Err(Error::new(
            ErrorKind::InvalidType,
            format!(
                "Vector field '{name}' holds a vector and not a text to embed. Use Generate::None to preserve supplied vector values."
            ),
        )),
    }
}

async fn run(job: &Job<'_>) -> Result<Vec<Vector>> {
    let vectors = job.client.embed(&job.inputs, &job.options).await?;
    if vectors.len() != job.inputs.len() {
        return Err(Error::new(
            ErrorKind::IntegrationInvalidResponse,
            format!(
                "Embedding client returned {} vectors for {} records.",
                vectors.len(),
                job.inputs.len()
            ),
        ));
    }
    let vectors = vectors.into_iter();
    vectors
        .map(|embedding| check_answer(embedding.vector))
        .collect()
}

/// An embedding client must give numbers.
pub(super) fn check_answer(vector: Vector) -> Result<Vector> {
    match vector {
        Vector::Other(_) => Err(Error::new(
            ErrorKind::InvalidType,
            "Embedding client returned an unsupported vector type.",
        )),
        vector => Ok(vector),
    }
}

fn finish(record: Encoded, index: usize, definition: &Definition) -> Result<StoredRecord> {
    let mut stored = StoredRecord {
        values: record.values,
        ..StoredRecord::default()
    };
    let mut vectors = record.vectors;
    for (field, settings) in definition.vectors() {
        let name = field.storage_name();
        let Some(source) = vectors.remove(name) else {
            continue;
        };
        if let Some(vector) = read_vector(source, field, settings, index)? {
            stored.vectors.insert(name.to_owned(), vector);
        }
    }
    Ok(stored)
}
