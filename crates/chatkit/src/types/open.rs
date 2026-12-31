//! Values with a field `type`. A newer version of `ChatKit` can send a type that this crate does not know.

use serde::Serialize;

/// Writes the field `type` in front of the other fields.
#[derive(Serialize)]
pub(super) struct Tagged<'a, T> {
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    #[serde(flatten)]
    pub(super) body: &'a T,
}

/// Makes an enum with one variant for each known type, and one for all others. A known type with a mistake is an error.
macro_rules! open_enum {
    (
        $(#[$meta:meta])*
        $name:ident { $($(#[$doc:meta])* $variant:ident($body:ty) = $tag:literal,)+ }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq)]
        #[non_exhaustive]
        pub enum $name {
            $($(#[$doc])* $variant($body),)+
            /// A type that this crate does not know, with all its fields. It is written as it was read.
            Unknown(agent_framework_core::types::JsonMap),
        }

        impl $name {
            /// The field `type`.
            #[must_use]
            pub fn type_name(&self) -> &str {
                match self {
                    $(Self::$variant(_) => $tag,)+
                    Self::Unknown(fields) => {
                        let kind = fields.get("type").and_then(serde_json::Value::as_str);
                        kind.unwrap_or_default()
                    }
                }
            }
        }

        $(impl From<$body> for $name {
            fn from(body: $body) -> Self {
                Self::$variant(body)
            }
        })+

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                match self {
                    $(Self::$variant(body) => {
                        $crate::types::open::Tagged { kind: $tag, body }.serialize(serializer)
                    })+
                    Self::Unknown(fields) => fields.serialize(serializer),
                }
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                use serde::de::Error;

                let fields = agent_framework_core::types::JsonMap::deserialize(from)?;
                match fields.get("type").and_then(serde_json::Value::as_str) {
                    $(Some($tag) => serde_json::from_value(serde_json::Value::Object(fields))
                        .map(Self::$variant)
                        .map_err(D::Error::custom),)+
                    Some(_) => Ok(Self::Unknown(fields)),
                    None => Err(D::Error::missing_field("type")),
                }
            }
        }
    };
}

pub(super) use open_enum;
