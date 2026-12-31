//! What a definition must look like.

use agent_framework_mongodb::driver::{ID, name_of};
use agent_framework_types::Result;
use agent_framework_vectors::store::Capabilities;
use agent_framework_vectors::{Definition, Element, Field, FieldType, IndexKind, Metric};

use crate::index::{Algorithm, VectorIndex};
use crate::{STORE, unsupported, wrong};

/// The search puts the score here, beside the fields of the document.
pub(crate) const SCORE: &str = "_af_documentdb_score";
/// The name of the option of a vector field that holds the options of this store.
const OPTIONS: &str = "azure_documentdb";
const LONGEST_INDEX_PATH: usize = 256;
const MOST_DIMENSIONS: usize = 2000;

pub(crate) fn capabilities() -> Capabilities {
    Capabilities::new(STORE)
        .key_types([FieldType::Text, FieldType::Integer])
        .elements([Element::Float32, Element::Float64])
        .index_kinds([
            IndexKind::Default,
            IndexKind::IvfFlat,
            IndexKind::Hnsw,
            IndexKind::DiskAnn,
        ])
        .metrics([
            Metric::Default,
            Metric::CosineSimilarity,
            Metric::DotProduct,
            Metric::EuclideanDistance,
        ])
}

fn check_name(field: &Field) -> Result<()> {
    let name = name_of(field);
    if name.is_empty() || name.contains(['\0', '.']) || name.starts_with('$') {
        return wrong(
            "Azure DocumentDB fields must be non-empty top-level names without '.', '$' prefixes, or NUL.",
        );
    }
    let is_indexed = field.as_vector().is_some() || field.is_indexed();
    if is_indexed && name.len() > LONGEST_INDEX_PATH {
        return wrong(format!(
            "Azure DocumentDB indexed field paths cannot exceed {LONGEST_INDEX_PATH} UTF-8 bytes."
        ));
    }
    if !field.is_key() && name == ID {
        return wrong("Only the key field can map to Azure DocumentDB '_id'.");
    }
    if name == SCORE {
        return wrong(format!(
            "Azure DocumentDB field name '{SCORE}' is reserved."
        ));
    }
    Ok(())
}

/// Checks a definition and gives the indexes of its vector fields.
pub(crate) fn check(collection: &str, definition: &Definition) -> Result<Vec<VectorIndex>> {
    capabilities().check(definition)?;
    if definition.key().is_auto_generated() {
        return unsupported(
            "Azure DocumentDB generated ObjectId keys are unsupported; provide a text or a whole number as the key.",
        );
    }
    let mut indexes = Vec::new();
    for field in definition.fields() {
        check_name(field)?;
        let options = field.provider_options().get(OPTIONS);
        let Some(settings) = field.as_vector() else {
            if options.is_some() {
                return unsupported("Azure DocumentDB has options only for vector fields.");
            }
            if field.is_full_text_indexed() {
                return unsupported(
                    "Azure DocumentDB full-text and hybrid search are not supported by this store.",
                );
            }
            continue;
        };
        if settings.dimensions > MOST_DIMENSIONS {
            return wrong(format!(
                "Azure DocumentDB vector dimensions must be between 1 and {MOST_DIMENSIONS}."
            ));
        }
        indexes.push(VectorIndex::new(
            collection,
            field.storage_name(),
            settings,
            Algorithm::read(&settings.index, options)?,
        )?);
    }
    Ok(indexes)
}
