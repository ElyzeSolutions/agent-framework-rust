//! The descriptor of a type.

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Serialize};

/// Says which values an executor takes and gives. It has a JSON form, so a checkpoint can hold it.
///
/// Two processes must use the same name for the same type. So the name is written by hand and does not come from the compiler.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DataType {
    /// Every value. The value decides at run time whether a handler can read it.
    Any,
    /// A type with a name.
    Named(Cow<'static, str>),
    /// A list with items of one type.
    List(Box<Self>),
    /// A map from text to values of one type.
    Map(Box<Self>),
    /// One of several types.
    OneOf(Vec<Self>),
}

impl DataType {
    /// A type with a name. Choose a name that stays the same when the code moves.
    #[must_use]
    pub const fn named(name: &'static str) -> Self {
        Self::Named(Cow::Borrowed(name))
    }

    /// A list with items of this type.
    #[must_use]
    pub fn list(item: Self) -> Self {
        Self::List(Box::new(item))
    }

    /// True when a handler for `target` can take each value of this type. `Any` fits on both sides.
    #[must_use]
    pub fn fits(&self, target: &Self) -> bool {
        self.compare(target, |members, target| {
            members.iter().all(|member| member.fits(target))
        })
    }

    /// True when at least one value of this type can fit. The value itself must then be read.
    pub(crate) fn can_fit(&self, target: &Self) -> bool {
        self.compare(target, |members, target| {
            members.iter().any(|member| member.can_fit(target))
        })
    }

    fn compare(&self, target: &Self, members: impl Fn(&[Self], &Self) -> bool + Copy) -> bool {
        match (self, target) {
            (Self::Any, _) | (_, Self::Any) => true,
            (Self::OneOf(own), target) => members(own, target),
            (source, Self::OneOf(allowed)) => {
                allowed.iter().any(|one| source.compare(one, members))
            }
            (Self::List(source), Self::List(target)) | (Self::Map(source), Self::Map(target)) => {
                source.compare(target, members)
            }
            (source, target) => source == target,
        }
    }

    /// The single types of this one.
    pub(crate) fn members(self) -> Vec<Self> {
        match self {
            Self::OneOf(members) => members.into_iter().flat_map(Self::members).collect(),
            single => vec![single],
        }
    }
}

impl fmt::Display for DataType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Any => f.write_str("any"),
            Self::Named(name) => f.write_str(name),
            Self::List(item) => write!(f, "list<{item}>"),
            Self::Map(value) => write!(f, "map<{value}>"),
            Self::OneOf(members) => {
                for (index, member) in members.iter().enumerate() {
                    if index > 0 {
                        f.write_str(" | ")?;
                    }
                    member.fmt(f)?;
                }
                Ok(())
            }
        }
    }
}

const ANY: &str = "any";

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Written {
    Name(Cow<'static, str>),
    List { list: Box<DataType> },
    Map { map: Box<DataType> },
    OneOf { any_of: Vec<DataType> },
}

impl Serialize for DataType {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let written = match self.clone() {
            Self::Any => Written::Name(Cow::Borrowed(ANY)),
            Self::Named(name) => Written::Name(name),
            Self::List(list) => Written::List { list },
            Self::Map(map) => Written::Map { map },
            Self::OneOf(any_of) => Written::OneOf { any_of },
        };
        written.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for DataType {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Written::deserialize(deserializer)? {
            Written::Name(name) if name == ANY => Self::Any,
            Written::Name(name) => Self::Named(name),
            Written::List { list } => Self::List(list),
            Written::Map { map } => Self::Map(map),
            Written::OneOf { any_of } => Self::OneOf(any_of),
        })
    }
}
