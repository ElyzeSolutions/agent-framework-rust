//! The two options that only NVIDIA has.

use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_openai::embeddings::EmbeddingDialect;

const OPTIONS: [(&str, &[&str]); 2] = [
    ("input_type", &["query", "passage"]),
    ("truncate", &["NONE", "START", "END"]),
];

/// The Embeddings API as NVIDIA speaks it.
pub(crate) struct Nvidia;

impl EmbeddingDialect for Nvidia {
    fn fields(&self, options: &EmbeddingOptions, fields: &mut JsonMap) -> Result<()> {
        for (name, known) in OPTIONS {
            let value = options.additional_properties.get(name);
            let Some(value) = value.filter(|value| !value.is_null()) else {
                continue;
            };
            if !value.as_str().is_some_and(|text| known.contains(&text)) {
                let text = format!(
                    "Unsupported NVIDIA embedding {name}: {value}. Use one of {}.",
                    known.join(", ")
                );
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
            fields.insert(name.to_owned(), value.clone());
        }
        Ok(())
    }
}
