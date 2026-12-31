//! A set of activities, as Graph writes it.

use std::fmt;
use std::ops::BitOr;

use serde::de::{Error as _, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::Activity;

/// The activities that a scope is for. In JSON it is a text such as `uploadText,downloadText`.
///
/// ```
/// use agent_framework_purview::model::ProtectionScopeActivities as Activities;
///
/// let both: Activities = serde_json::from_str(r#""uploadText, downloadText""#).unwrap();
/// assert_eq!(both, Activities::UPLOAD_TEXT | Activities::DOWNLOAD_TEXT);
/// assert!(both.contains(Activities::UPLOAD_TEXT));
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ProtectionScopeActivities(u32);

impl ProtectionScopeActivities {
    /// No activity.
    pub const NONE: Self = Self(0);
    /// A person sends a text.
    pub const UPLOAD_TEXT: Self = Self(1);
    /// A person sends a file.
    pub const UPLOAD_FILE: Self = Self(2);
    /// A person gets a text.
    pub const DOWNLOAD_TEXT: Self = Self(4);
    /// A person gets a file.
    pub const DOWNLOAD_FILE: Self = Self(8);
    /// An activity that this version does not know.
    pub const UNKNOWN_FUTURE_VALUE: Self = Self(16);

    const NAMES: [(&'static str, Self); 4] = [
        ("uploadText", Self::UPLOAD_TEXT),
        ("uploadFile", Self::UPLOAD_FILE),
        ("downloadText", Self::DOWNLOAD_TEXT),
        ("downloadFile", Self::DOWNLOAD_FILE),
    ];

    /// The number of the set. Each activity is one bit.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// True when this set is not empty and has all activities of the other one.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 != 0 && self.0 & other.0 == other.0
    }

    /// Reads names with commas between them. An unknown name becomes [`UNKNOWN_FUTURE_VALUE`](Self::UNKNOWN_FUTURE_VALUE).
    #[must_use]
    pub fn from_names(names: &str) -> Self {
        let names = names.split(',').map(str::trim);
        let names = names.filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("none"));
        names.map(Self::from_name).fold(Self::NONE, Self::bitor)
    }

    fn from_name(name: &str) -> Self {
        let mut known = Self::NAMES.iter();
        let known = known.find(|(text, _)| text.eq_ignore_ascii_case(name));
        known.map_or(Self::UNKNOWN_FUTURE_VALUE, |(_, activity)| *activity)
    }
}

impl From<&Activity> for ProtectionScopeActivities {
    fn from(activity: &Activity) -> Self {
        if *activity == Activity::UNKNOWN {
            Self::NONE
        } else {
            Self::from_name(activity.as_str())
        }
    }
}

impl BitOr for ProtectionScopeActivities {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl fmt::Display for ProtectionScopeActivities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = Self::NAMES.iter();
        let names = names.filter(|(_, activity)| self.contains(*activity));
        let names: Vec<_> = names.map(|(name, _)| *name).collect();
        f.write_str(&if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(",")
        })
    }
}

impl Serialize for ProtectionScopeActivities {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Graph writes a text. A number or a list is allowed too.
impl<'de> Deserialize<'de> for ProtectionScopeActivities {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Read;

        impl<'de> Visitor<'de> for Read {
            type Value = ProtectionScopeActivities;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("names of activities")
            }

            fn visit_str<E>(self, names: &str) -> Result<Self::Value, E> {
                Ok(ProtectionScopeActivities::from_names(names))
            }

            fn visit_u64<E: serde::de::Error>(self, bits: u64) -> Result<Self::Value, E> {
                let bits = u32::try_from(bits).map_err(|_| E::custom("too many activities"))?;
                Ok(ProtectionScopeActivities(bits))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Self::Value, A::Error> {
                let mut all = ProtectionScopeActivities::NONE;
                while let Some(one) = list.next_element::<serde_json::Value>()? {
                    let one = Self::Value::deserialize(one).map_err(A::Error::custom)?;
                    all = all | one;
                }
                Ok(all)
            }
        }

        deserializer.deserialize_any(Read)
    }
}
