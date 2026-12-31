//! How much two texts mean the same, by their vectors.

use agent_framework_core::ChatRequest;
use agent_framework_core::embedding::{EmbeddingClient, EmbeddingOptions};
use agent_framework_core::types::{Content, Error, ErrorKind, Message, Result, Role};

/// The text of the last message of the person. `None` when it is blank.
pub(crate) fn last_question(request: &ChatRequest) -> Option<String> {
    let questions = request.messages.visible();
    questions
        .filter(|message| message.role == Role::USER)
        .last()
        .map(Message::text)
        .filter(|text| !text.trim().is_empty())
}

/// The vectors of texts, one for each text, all with the same length.
pub(crate) async fn vectors(
    client: &dyn EmbeddingClient,
    texts: impl IntoIterator<Item = &str>,
) -> Result<Vec<Vec<f32>>> {
    let inputs: Vec<Content> = texts.into_iter().map(Content::text).collect();
    let answer = client.embed(&inputs, &EmbeddingOptions::new()).await?;
    if answer.len() != inputs.len() {
        return Err(unusable(format!(
            "Expected {} embeddings to be generated, but received {}.",
            inputs.len(),
            answer.len()
        )));
    }
    let vectors = answer.iter().map(|embedding| embedding.vector.to_f32());
    let vectors: Option<Vec<_>> = vectors.collect();
    let vectors =
        vectors.ok_or_else(|| unusable("The embeddings are not lists of 32 bit numbers."))?;
    let length = vectors.first().map_or(0, Vec::len);
    if !vectors.is_empty() && length == 0 {
        return Err(unusable("An embedding must not be empty."));
    }
    if vectors.iter().any(|vector| vector.len() != length) {
        return Err(unusable("All embeddings must have the same dimension."));
    }
    Ok(vectors)
}

/// The cosine of the angle between two vectors: 1 for the same direction. A vector without a direction gives 0.
///
/// # Errors
///
/// The vectors have different lengths.
pub(crate) fn cosine(one: &[f32], two: &[f32]) -> Result<f64> {
    if one.len() != two.len() {
        return Err(unusable(format!(
            "The embeddings have different dimensions: {} and {}.",
            one.len(),
            two.len()
        )));
    }
    let (mut product, mut first, mut second) = (0.0, 0.0, 0.0);
    for (one, two) in one.iter().zip(two) {
        let (one, two) = (f64::from(*one), f64::from(*two));
        product += one * two;
        first += one * one;
        second += two * two;
    }
    let lengths: f64 = first.sqrt() * second.sqrt();
    let cosine = product / lengths;
    Ok(if cosine.is_finite() { cosine } else { 0.0 })
}

fn unusable(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}
