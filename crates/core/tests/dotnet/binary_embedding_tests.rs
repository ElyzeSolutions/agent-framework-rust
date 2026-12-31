use agent_framework_core::embedding::Embedding;
use agent_framework_core::embedding::{Bits, Vector};
use serde_json::{Value, json};

fn read(json: &str) -> serde_json::Result<Embedding> {
    serde_json::from_str(json)
}

#[test]
fn serialization_roundtrips() {
    for length in (0..64).chain([10_000]) {
        let text: String = (0..length)
            .map(|index| if index * index % 7 < 3 { '1' } else { '0' })
            .collect();
        let embedding = Embedding::new(Vector::Bits(Bits::parse(&text).unwrap()));
        let json = serde_json::to_value(&embedding).unwrap();
        assert_eq!(json, json!({"$type": "binary", "vector": text}));
        assert_eq!(
            serde_json::from_value::<Embedding>(json).unwrap(),
            embedding
        );
    }
}

#[test]
fn derialization_supports_encoded_bits() {
    let json = r#"{"$type":"binary","vector":"\u0030\u0031\u0030\u0031\u0030\u0031"}"#;
    let expected = Vector::Bits(Bits::parse("010101").unwrap());
    assert_eq!(read(json).unwrap().vector, expected);
}

#[test]
fn derialization_invalid_binary_embedding_throws() {
    let wrong: [Value; 4] = [json!("0\u{32}"), json!("02"), json!(" "), json!(10101)];
    for vector in wrong {
        let json = json!({"$type": "binary", "vector": vector}).to_string();
        assert!(read(&json).is_err(), "{json}");
    }
}
