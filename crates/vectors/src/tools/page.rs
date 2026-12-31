//! The number of results: fixed, or a choice of the model.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde_json::Value;

use crate::filter::Param;

/// How many results a search tool gives or leaves out: a number of the program, or a parameter for the model.
///
/// A parameter needs a whole number type, a minimum, a maximum, and a default or `required`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum PageValue {
    /// A number of the program.
    Fixed(usize),
    /// The model says it.
    Param(Box<Param>),
}

impl From<usize> for PageValue {
    fn from(value: usize) -> Self {
        Self::Fixed(value)
    }
}

impl From<Param> for PageValue {
    fn from(param: Param) -> Self {
        Self::Param(Box::new(param))
    }
}

impl PageValue {
    pub(super) fn param(&self) -> Option<&Param> {
        match self {
            Self::Fixed(_) => None,
            Self::Param(param) => Some(param),
        }
    }

    /// `smallest` is 1 for `top` and 0 for `skip`.
    pub(super) fn check(&self, name: &str, smallest: u32) -> Result<()> {
        let wrong = |message: String| Err(Error::new(ErrorKind::InvalidValue, message));
        let param = match self {
            Self::Fixed(0) if smallest > 0 => {
                return wrong(format!("{name} must be greater than zero."));
            }
            Self::Fixed(_) => return Ok(()),
            Self::Param(param) => param,
        };
        if param.omits_null() {
            return wrong(format!("The {name} Param does not support omit_if_null."));
        }
        if !param.is_required() && !param.has_default() {
            return wrong(format!(
                "A model-set {name} Param must be required or declare a default."
            ));
        }
        if param.schema()?.get("type").and_then(Value::as_str) != Some("integer") {
            return wrong(format!("The {name} Param must use an integer type."));
        }
        let (minimum, maximum) = param.limits();
        let minimum = minimum.and_then(Value::as_f64);
        if minimum.is_none_or(|minimum| minimum < f64::from(smallest)) {
            return wrong(format!(
                "The {name} Param must declare a minimum of at least {smallest}."
            ));
        }
        let maximum = maximum.and_then(Value::as_u64);
        if maximum.is_none_or(|maximum| maximum < u64::from(smallest)) {
            return wrong(format!(
                "The {name} Param must declare a finite integer maximum."
            ));
        }
        Ok(())
    }

    /// The number for one call. The arguments have passed the check of the parameter.
    pub(super) fn resolve(&self, name: &str, arguments: &JsonMap) -> Result<usize> {
        let param = match self {
            Self::Fixed(value) => return Ok(*value),
            Self::Param(param) => param,
        };
        let value = param.resolve(arguments)?.as_ref().and_then(Value::as_u64);
        let value = value.and_then(|value| usize::try_from(value).ok());
        value.ok_or_else(|| {
            let text = format!(
                "Search parameter '{}' for {name} must be an integer.",
                param.name()
            );
            Error::new(ErrorKind::InvalidType, text)
        })
    }
}
