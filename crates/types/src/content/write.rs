//! Writes a content as JSON.

use serde::{Serialize, Serializer};

use super::{Content, ContentKind, MergeMode};
use crate::{Annotation, JsonMap};

/// The JSON object. The fields of the kind stand beside the shared ones.
#[derive(Serialize)]
struct Written<'a> {
    #[serde(rename = "type")]
    type_name: &'a str,
    #[serde(flatten)]
    kind: &'a ContentKind,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    user_input_request: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    merge_mode: Option<MergeMode>,
    additional_properties: &'a JsonMap,
    #[serde(skip_serializing_if = "Option::is_none")]
    annotations: Option<&'a [Annotation]>,
    #[serde(flatten)]
    unknown: &'a JsonMap,
}

impl Serialize for Content {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Written {
            type_name: self.type_name(),
            kind: &self.kind,
            user_input_request: self.user_input_request,
            merge_mode: self.merge_mode,
            additional_properties: &self.additional_properties,
            annotations: self.annotations.as_deref(),
            unknown: &self.unknown,
        }
        .serialize(serializer)
    }
}
