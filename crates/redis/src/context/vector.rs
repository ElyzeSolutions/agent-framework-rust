//! Vectors for the memories.

use std::sync::Arc;

use agent_framework_core::embedding::{Element, EmbeddingClient, EmbeddingOptions};
use agent_framework_types::{Content, Error, ErrorKind, Result};
use half::{bf16, f16};

use crate::index::VectorIndex;

/// Makes the vectors, and says where they are.
#[derive(Clone)]
pub(super) struct Embedder {
    pub(super) field: String,
    pub(super) dimensions: usize,
    pub(super) client: Arc<dyn EmbeddingClient>,
}

/// The name that the server has for a type of numbers.
pub(super) fn element_name(element: &Element) -> Option<&'static str> {
    match element.as_str() {
        "float16" => Some("FLOAT16"),
        "float32" => Some("FLOAT32"),
        "float64" => Some("FLOAT64"),
        "bfloat16" => Some("BFLOAT16"),
        _ => None,
    }
}

impl Embedder {
    /// The bytes of one vector for each text.
    pub(super) async fn embed(&self, texts: &[&str], index: &VectorIndex) -> Result<Vec<Vec<u8>>> {
        let inputs: Vec<_> = texts.iter().map(|text| Content::text(*text)).collect();
        let mut options = EmbeddingOptions::default();
        options.dimensions = Some(self.dimensions);
        let vectors = self.client.embed(&inputs, &options).await?.items;
        if vectors.len() != texts.len() {
            return Err(wrong_answer(format!(
                "The embedder gave {} vectors for {} texts.",
                vectors.len(),
                texts.len()
            )));
        }
        let vectors = vectors.iter();
        let vectors = vectors.map(|vector| self.encode(vector.vector.to_f64(), index.element));
        vectors.collect()
    }

    fn encode(&self, numbers: Option<Vec<f64>>, element: &str) -> Result<Vec<u8>> {
        let numbers = numbers.filter(|numbers| {
            numbers.len() == self.dimensions && numbers.iter().all(|number| number.is_finite())
        });
        let Some(numbers) = numbers else {
            return Err(wrong_answer(format!(
                "The embedder gave something else than {} numbers.",
                self.dimensions
            )));
        };
        let numbers = numbers.into_iter();
        Ok(match element {
            "FLOAT64" => numbers.flat_map(f64::to_le_bytes).collect(),
            "FLOAT16" => numbers
                .flat_map(|number| f16::from_f64(number).to_le_bytes())
                .collect(),
            "BFLOAT16" => numbers
                .flat_map(|number| bf16::from_f64(number).to_le_bytes())
                .collect(),
            _ => numbers.flat_map(small).collect(),
        })
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the index has 32 bit floats, as nearly all models"
)]
fn small(number: f64) -> [u8; 4] {
    (number as f32).to_le_bytes()
}

fn wrong_answer(text: String) -> Error {
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}
