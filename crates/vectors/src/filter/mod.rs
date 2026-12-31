//! Filters as data.
//!
//! A program writes a [`Filter`]. The framework checks it and gives the store a [`Condition`](crate::store::Condition): it has no
//! parameters any more, and it says which field and which operator is meant. No value is ever a part of a query text.

mod check;
mod condition;
mod evaluate;
mod param;
mod param_type;
mod value;

use std::fmt;
use std::ops::Not;

pub(crate) use check::{check, resolve};
pub(crate) use condition::to_condition;
pub use condition::{Condition, FieldCondition, ProviderValue, Test};
pub(crate) use evaluate::compare_values;
pub use param::Param;
pub use param_type::ParamType;
pub use value::FilterValue;

/// Which records a search or a list gives.
///
/// ```
/// use agent_framework_vectors::Filter;
///
/// let travel = Filter::eq("category", "travel");
/// let good = Filter::gte("rating", 4).or(Filter::contains("tags", "editor's choice"));
/// let both = travel.and(good);
/// ```
///
/// The operations check a filter before they do anything else. A field is a field of the definition; after a dot it can name a value
/// inside of it, when the store can do that.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Filter {
    /// A test of one field.
    Field {
        /// The name of the field.
        field: String,
        /// The test.
        operator: Operator,
        /// What the field is compared with.
        value: FilterValue,
    },
    /// All must be true.
    And(Vec<Filter>),
    /// At least one must be true.
    Or(Vec<Filter>),
    /// The filter must not be true.
    Not(Box<Filter>),
}

macro_rules! operators {
    ($($(#[$doc:meta])* $name:ident => $text:literal,)*) => {
        /// How a field is tested.
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum Operator {
            $($(#[$doc])* $name,)*
            /// An operator that one store has. Its name starts with the name of the store: `azure_ai_search.match`.
            Provider(String),
        }

        impl Operator {
            /// The name.
            #[must_use]
            pub fn as_str(&self) -> &str {
                match self {
                    $(Self::$name => $text,)*
                    Self::Provider(name) => name,
                }
            }
        }

        impl From<&str> for Operator {
            fn from(name: &str) -> Self {
                match name {
                    $($text => Self::$name,)*
                    _ => Self::Provider(name.to_owned()),
                }
            }
        }
    };
}

operators! {
    /// Equal.
    Eq => "eq",
    /// Not equal.
    Ne => "ne",
    /// Greater.
    Gt => "gt",
    /// Greater or equal.
    Gte => "gte",
    /// Less.
    Lt => "lt",
    /// Less or equal.
    Lte => "lte",
    /// Between two values, with both of them.
    Between => "between",
    /// One of several values.
    In => "in",
    /// None of several values.
    NotIn => "not_in",
    /// The field is null or not there.
    IsNull => "is_null",
    /// The field has a value.
    IsNotNull => "is_not_null",
    /// The field is there. It can be null.
    Exists => "exists",
    /// The list in the field has this item.
    Contains => "contains",
    /// The list in the field has one of these items.
    ContainsAny => "contains_any",
    /// The list in the field has all these items.
    ContainsAll => "contains_all",
    /// The text starts like this.
    StartsWith => "starts_with",
    /// The text ends like this.
    EndsWith => "ends_with",
    /// The text has this in it.
    ContainsText => "contains_text",
}

impl fmt::Display for Operator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

macro_rules! tests {
    ($($(#[$doc:meta])* $name:ident => $operator:ident,)*) => {
        $($(#[$doc])*
        pub fn $name(field: impl Into<String>, value: impl Into<FilterValue>) -> Self {
            Self::new(field, Operator::$operator, value)
        })*
    };
}

impl Filter {
    /// A test of a field with any operator. The short forms below are easier to read.
    pub fn new(
        field: impl Into<String>,
        operator: impl Into<Operator>,
        value: impl Into<FilterValue>,
    ) -> Self {
        Self::Field {
            field: field.into(),
            operator: operator.into(),
            value: value.into(),
        }
    }

    tests! {
        /// The field is equal to the value. A bool is never equal to a number.
        eq => Eq,
        /// The field is not equal to the value.
        ne => Ne,
        /// The field is greater.
        gt => Gt,
        /// The field is greater or equal.
        gte => Gte,
        /// The field is less.
        lt => Lt,
        /// The field is less or equal.
        lte => Lte,
        /// The field is one of these values.
        is_in => In,
        /// The field is none of these values.
        not_in => NotIn,
        /// The list in the field has this item.
        contains => Contains,
        /// The list in the field has one of these items.
        contains_any => ContainsAny,
        /// The list in the field has all these items.
        contains_all => ContainsAll,
        /// The text starts with the value.
        starts_with => StartsWith,
        /// The text ends with the value.
        ends_with => EndsWith,
        /// The text has the value in it.
        contains_text => ContainsText,
    }

    /// The field is between two values, or equal to one of them.
    pub fn between<T: Into<FilterValue>>(field: impl Into<String>, from: T, to: T) -> Self {
        Self::new(field, Operator::Between, vec![from, to])
    }

    /// The field is null or not there.
    pub fn is_null(field: impl Into<String>) -> Self {
        Self::new(field, Operator::IsNull, FilterValue::None)
    }

    /// The field has a value.
    pub fn is_not_null(field: impl Into<String>) -> Self {
        Self::new(field, Operator::IsNotNull, FilterValue::None)
    }

    /// The field is there. It can be null.
    pub fn exists(field: impl Into<String>) -> Self {
        Self::new(field, Operator::Exists, FilterValue::None)
    }

    /// All these filters must be true.
    pub fn all(filters: impl IntoIterator<Item = Self>) -> Self {
        Self::And(filters.into_iter().collect())
    }

    /// At least one of these filters must be true.
    pub fn any(filters: impl IntoIterator<Item = Self>) -> Self {
        Self::Or(filters.into_iter().collect())
    }

    /// Both must be true.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        match self {
            Self::And(mut parts) => {
                parts.push(other);
                Self::And(parts)
            }
            first => Self::And(vec![first, other]),
        }
    }

    /// One of both must be true.
    #[must_use]
    pub fn or(self, other: Self) -> Self {
        match self {
            Self::Or(mut parts) => {
                parts.push(other);
                Self::Or(parts)
            }
            first => Self::Or(vec![first, other]),
        }
    }

    /// The parameters in this filter, in order. The same one can be there twice.
    pub(crate) fn params(&self) -> Vec<&Param> {
        match self {
            Self::Field {
                value: FilterValue::Param(param),
                ..
            } => vec![param],
            Self::Field {
                value: FilterValue::Filter(filter),
                ..
            } => filter.params(),
            Self::Field { .. } => Vec::new(),
            Self::And(parts) | Self::Or(parts) => parts.iter().flat_map(Self::params).collect(),
            Self::Not(part) => part.params(),
        }
    }
}

/// `!filter`: the filter must not be true.
impl Not for Filter {
    type Output = Self;

    fn not(self) -> Self {
        Self::Not(Box::new(self))
    }
}
