//! Vectors and counts from the answers of the service.

use agent_framework_core::embedding::{Element, Embedding, Embeddings, Vector};
use agent_framework_core::types::{Error, ErrorKind, Result, UsageDetails};
use serde_json::Value;

/// Collects the answers to all requests of one call.
pub(super) struct Reader<'a> {
    model: &'a str,
    dimensions: Option<usize>,
    items: Vec<Embedding>,
    /// The sum of the tokens. `None` after an answer without a count, because a part of a sum helps nobody.
    tokens: Option<i64>,
    letters: Option<u64>,
}

pub(super) fn invalid(what: &str) -> Error {
    let text = format!("Gemini embeddings returned {what}.");
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}

impl<'a> Reader<'a> {
    pub(super) fn new(model: &'a str, dimensions: Option<usize>) -> Self {
        Self {
            model,
            dimensions,
            items: Vec::new(),
            tokens: Some(0),
            letters: Some(0),
        }
    }

    /// Reads the answer to `batchEmbedContents`.
    pub(super) fn add_batch(&mut self, answer: &Value, inputs: usize) -> Result<()> {
        if !answer.is_object() {
            return Err(invalid("an invalid response"));
        }
        let found = answer.get("embeddings").and_then(Value::as_array);
        let found = found.map_or_default(Vec::as_slice);
        check_count(found.len(), inputs)?;
        for embedding in found {
            let counts = embedding.get("statistics").unwrap_or(&Value::Null);
            self.add(embedding, counts.get("tokenCount"), counts.get("truncated"))?;
        }
        self.add_letters(answer);
        Ok(())
    }

    /// Reads the answer to `embedContent` of Vertex AI.
    pub(super) fn add_vertex(&mut self, answer: &Value) -> Result<()> {
        if !answer.is_object() {
            return Err(invalid("an invalid response"));
        }
        let found = answer.get("embedding").filter(|found| !found.is_null());
        check_count(usize::from(found.is_some()), 1)?;
        let embedding = found.unwrap_or(&Value::Null);
        let tokens = answer
            .get("usageMetadata")
            .and_then(|usage| usage.get("promptTokenCount"));
        self.add(embedding, tokens, answer.get("truncated"))?;
        self.add_letters(answer);
        Ok(())
    }

    fn add(
        &mut self,
        item: &Value,
        tokens: Option<&Value>,
        truncated: Option<&Value>,
    ) -> Result<()> {
        if !item.is_object() {
            return Err(invalid("an invalid embedding"));
        }
        let is_list = |values: &&Value| values.as_array().is_some_and(|list| !list.is_empty());
        let values = item.get("values").filter(is_list);
        let vector = values
            .and_then(|values| {
                Vector::from_json(values.clone(), &Element::Float32)
                    .ok()
                    .flatten()
            })
            .ok_or_else(|| invalid("an invalid vector"))?;
        let length = vector.dimensions().unwrap_or_default();
        if let Some(wanted) = self.dimensions.filter(|wanted| *wanted != length) {
            return Err(invalid(&format!("{length} dimensions; requested {wanted}")));
        }
        let count = match tokens.filter(|count| !count.is_null()) {
            None => None,
            Some(count) => match count.as_f64() {
                Some(number) if number >= 0.0 => whole(count),
                _ => return Err(invalid("an invalid token count")),
            },
        };
        self.tokens = self
            .tokens
            .zip(count)
            .map(|(sum, count)| sum.saturating_add(count));
        let mut embedding = Embedding::new(vector).model(self.model);
        if let Some(truncated) = truncated.filter(|value| !value.is_null()) {
            let more = &mut embedding.additional_properties;
            more.insert("truncated".to_owned(), truncated.clone());
        }
        self.items.push(embedding);
        Ok(())
    }

    fn add_letters(&mut self, answer: &Value) {
        let count = answer.pointer("/metadata/billableCharacterCount");
        let count = count.and_then(Value::as_u64);
        self.letters = self
            .letters
            .zip(count)
            .map(|(sum, count)| sum.saturating_add(count));
    }

    pub(super) fn finish(self) -> Embeddings {
        let mut all = Embeddings::new(self.items);
        if let Some(tokens) = self.tokens {
            let usage = UsageDetails::new().with(UsageDetails::INPUT, tokens);
            all = all.with_usage(usage.with(UsageDetails::TOTAL, tokens));
        }
        if let Some(letters) = self.letters {
            let more = &mut all.additional_properties;
            more.insert("billable_character_count".to_owned(), letters.into());
        }
        all
    }
}

fn check_count(vectors: usize, inputs: usize) -> Result<()> {
    if vectors == inputs {
        return Ok(());
    }
    Err(invalid(&format!("{vectors} vectors for {inputs} inputs")))
}

/// Google writes some counts as a number with a point.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the number has no part behind the point and is small enough"
)]
fn whole(count: &Value) -> Option<i64> {
    count.as_i64().or_else(|| {
        let number = count.as_f64()?;
        (number.fract() == 0.0 && number < 9_007_199_254_740_992.0).then_some(number as i64)
    })
}
