//! What Foundry adds to the Embeddings API.

use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_openai::embeddings::EmbeddingDialect;
use agent_framework_transport::usage::FeatureMask;
use serde_json::Value;

use crate::features;
use crate::project::wrong;

pub(super) struct Models {
    pub(super) usage: &'static FeatureMask,
}

impl EmbeddingDialect for Models {
    fn fields(&self, options: &EmbeddingOptions, fields: &mut JsonMap) -> Result<()> {
        let open = |name: &str| {
            let value = options.additional_properties.get(name)?;
            Some(value).filter(|value| !value.is_null())
        };
        match open("extra_parameters") {
            None => {}
            // The answer would belong to other texts than the ones of the caller.
            Some(Value::Object(more)) if more.contains_key("input") => {
                return Err(wrong("'extra_parameters' cannot replace the inputs."));
            }
            Some(Value::Object(more)) => fields.extend(more.clone()),
            Some(_) => return Err(wrong("'extra_parameters' must be a mapping.")),
        }
        if let Some(kind) = open("input_type").filter(|kind| kind.as_str() != Some("")) {
            fields.insert("input_type".to_owned(), kind.clone());
        }
        // Nothing can stop the request after this.
        self.usage.mark(features::EMBEDDINGS);
        Ok(())
    }
}
