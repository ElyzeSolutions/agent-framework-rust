//! `OpenAIEmbeddingGeneratorTests.cs`

use agent_framework_core::embedding::EmbeddingOptions;
use agent_framework_core::types::UsageDetails;
use serde_json::{Value, json};

use crate::embeddings::{MODEL, answer, client_of, embed, read, service};

/// .NET also says when the vectors were made, with the clock of the program. Python does not.
#[test]
fn get_embeddings_async_expected_request_response() {
    let body = include_str!("open_ai_embedding_generator_tests/answer.json");
    let service = service(&serde_json::from_str(body).unwrap());
    let texts = ["hello, world!", "red, white, blue"];
    let result = embed(&client_of(&service), &texts, &EmbeddingOptions::new()).unwrap();
    let expected = json!({"input": texts, "model": MODEL, "encoding_format": "base64"});
    assert_eq!(service.body(), expected);
    assert_eq!(result.len(), 2);
    let usage = result.usage.as_ref().unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(9));
    assert_eq!(usage.get(UsageDetails::TOTAL), Some(9));
    for embedding in &result {
        assert_eq!(embedding.model.as_deref(), Some(MODEL));
        let vector = embedding.vector.to_f32().unwrap();
        assert_eq!(vector.len(), 1536);
        // The vectors of this model have the length 1, so each number is read well.
        let length: f32 = vector.iter().map(|number| number * number).sum();
        assert!((length - 1.0).abs() < 1e-3, "{length}");
    }
}

fn assert_no_usage(body: &Value) {
    let result = read(body, 1).unwrap();
    assert_eq!(result.usage, None);
    assert_eq!(result[0].model.as_deref(), Some(MODEL));
    assert_eq!(result[0].dimensions(), Some(1));
}

#[test]
fn embedding_generation_options_missing_usage_ignored() {
    let mut body = answer(&["AAAAAA==".into()]);
    body.as_object_mut().unwrap().remove("usage");
    assert_no_usage(&body);
}

#[test]
fn embedding_generation_options_null_usage_ignored() {
    let mut body = answer(&["AAAAAA==".into()]);
    body["usage"] = Value::Null;
    assert_no_usage(&body);
}
