//! The JSON form of an embedding, for a cache or a file. It names the kind of number, and .NET reads and writes the same form.

use agent_framework_types::JsonMap;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::Embedding;
use crate::bits::Bits;
use crate::definition::Element;
use crate::vector::Vector;

#[derive(Serialize, Deserialize)]
struct Form {
    #[serde(rename = "$type")]
    kind: String,
    vector: Value,
    #[serde(rename = "createdAt", default, skip_serializing_if = "Option::is_none")]
    created_at: Option<String>,
    #[serde(rename = "modelId", default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dimensions: Option<usize>,
    #[serde(
        rename = "additionalProperties",
        default,
        skip_serializing_if = "JsonMap::is_empty"
    )]
    additional_properties: JsonMap,
}

impl Serialize for Embedding {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (kind, vector) = match &self.vector {
            Vector::Bits(bits) => ("binary", Value::String(bits.to_string())),
            Vector::U8(bytes) => ("uint8", Value::String(STANDARD.encode(bytes))),
            Vector::I8(_) => ("int8", self.vector.to_json()),
            Vector::F16(_) => ("float16", self.vector.to_json()),
            Vector::F32(_) => ("float32", self.vector.to_json()),
            Vector::F64(_) => ("float64", self.vector.to_json()),
            Vector::I64(_) => ("int64", self.vector.to_json()),
            Vector::U64(_) => ("uint64", self.vector.to_json()),
            Vector::Other(_) => {
                return Err(S::Error::custom(
                    "an embedding must have a vector of numbers",
                ));
            }
        };
        let form = Form {
            kind: kind.to_owned(),
            vector,
            created_at: self.created_at.clone(),
            model: self.model.clone(),
            dimensions: self.given_dimensions,
            additional_properties: self.additional_properties.clone(),
        };
        form.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Embedding {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let form = Form::deserialize(deserializer)?;
        let vector = match (form.kind.as_str(), form.vector) {
            ("binary", Value::String(text)) => {
                Vector::Bits(Bits::parse(&text).map_err(D::Error::custom)?)
            }
            ("uint8", Value::String(text)) => {
                Vector::U8(STANDARD.decode(text).map_err(D::Error::custom)?)
            }
            ("binary", _) => return Err(D::Error::custom("a binary vector must be a text")),
            (kind, vector @ Value::Array(_)) => match Element::from(kind) {
                Element::Other(_) => {
                    return Err(D::Error::custom(format!("unknown kind of vector '{kind}'")));
                }
                element => Vector::from_json(vector, &element)
                    .map_err(D::Error::custom)?
                    .ok_or_else(|| D::Error::custom("the vector is missing"))?,
            },
            _ => return Err(D::Error::custom("a vector must be a list of numbers")),
        };
        Ok(Self {
            vector,
            model: form.model,
            given_dimensions: form.dimensions,
            created_at: form.created_at,
            additional_properties: form.additional_properties,
        })
    }
}
