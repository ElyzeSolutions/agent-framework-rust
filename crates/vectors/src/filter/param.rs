//! A value that the model gives to a search tool.

use std::cmp::Ordering;

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde_json::{Map, Value};

use super::ParamType;
use super::check::check_name;
use crate::equal::compare_numbers;

const MAX_DEPTH: usize = 16;
const MAX_NODES: usize = 256;

/// A value that the model gives to a search tool. It stands in the place of a whole value of a filter, or of `top` or `skip`.
///
/// ```
/// use agent_framework_vectors::{Filter, Param, ParamType};
///
/// let category = Param::new("category", ParamType::one_of(["travel", "work"]))
///     .description("The category to look in.")
///     .required();
/// let filter = Filter::eq("tenant", "acme").and(Filter::eq("category", category));
/// ```
///
/// When the model leaves out a parameter that is not required and has no default, its condition goes away. The other conditions stay: the
/// model can never remove a condition that has no parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    name: String,
    ty: ParamType,
    required: bool,
    default: Option<Value>,
    omit_if_null: bool,
    description: Option<String>,
    minimum: Option<Value>,
    maximum: Option<Value>,
    min_length: Option<usize>,
    max_length: Option<usize>,
}

impl Param {
    /// A parameter that the model can leave out.
    pub fn new(name: impl Into<String>, ty: ParamType) -> Self {
        Self {
            name: name.into(),
            ty,
            required: false,
            default: None,
            omit_if_null: false,
            description: None,
            minimum: None,
            maximum: None,
            min_length: None,
            max_length: None,
        }
    }

    /// The model must give it.
    #[must_use]
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// The value when the model gives none.
    #[must_use]
    pub fn default_value(mut self, value: impl Into<Value>) -> Self {
        self.default = Some(value.into());
        self
    }

    /// Null removes the condition, in the same way as no value. The type must have null, and the default must be null.
    #[must_use]
    pub fn omit_if_null(mut self) -> Self {
        self.omit_if_null = true;
        self
    }

    /// What the model reads about it.
    #[must_use]
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// The smallest number.
    #[must_use]
    pub fn minimum(mut self, value: impl Into<Value>) -> Self {
        self.minimum = Some(value.into());
        self
    }

    /// The biggest number.
    #[must_use]
    pub fn maximum(mut self, value: impl Into<Value>) -> Self {
        self.maximum = Some(value.into());
        self
    }

    /// The smallest length of a text, a list or a map.
    #[must_use]
    pub fn min_length(mut self, length: usize) -> Self {
        self.min_length = Some(length);
        self
    }

    /// The biggest length of a text, a list or a map.
    #[must_use]
    pub fn max_length(mut self, length: usize) -> Self {
        self.max_length = Some(length);
        self
    }

    /// The name that the model sees.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// True when the model must give it.
    #[must_use]
    pub fn is_required(&self) -> bool {
        self.required
    }

    pub(crate) fn has_default(&self) -> bool {
        self.default.is_some()
    }

    pub(crate) fn omits_null(&self) -> bool {
        self.omit_if_null
    }

    pub(crate) fn limits(&self) -> (Option<&Value>, Option<&Value>) {
        (self.minimum.as_ref(), self.maximum.as_ref())
    }

    /// Checks the declaration.
    ///
    /// # Errors
    ///
    /// The declaration has a mistake.
    pub fn check(&self) -> Result<()> {
        self.schema().map(drop)
    }

    /// The JSON schema of the parameter. A mistake in the declaration is an error.
    ///
    /// # Errors
    ///
    /// The declaration has a mistake.
    pub fn schema(&self) -> Result<Value> {
        check_name(&self.name, "Parameter name", false)?;
        if self.name == "query" {
            return wrong("'query' is reserved by vector search tools.");
        }
        if self.required && self.default.is_some() {
            return wrong("A required parameter cannot declare a default.");
        }
        if self.omit_if_null && self.default != Some(Value::Null) {
            return wrong("Param omit_if_null requires an explicit default of null.");
        }
        self.check_limits()?;
        if let Some(default) = &self.default {
            check_size(default)?;
        }
        let mut schema = self.ty.schema()?;
        let types = self.ty.json_types();
        if self.omit_if_null && !types.contains(&"null") {
            return wrong("Param omit_if_null requires a value type that accepts null.");
        }
        let types: Vec<_> = types.into_iter().filter(|ty| *ty != "null").collect();
        let numeric = |ty: &&str| matches!(*ty, "integer" | "number");
        if (self.minimum.is_some() || self.maximum.is_some())
            && (types.is_empty() || !types.iter().all(numeric))
        {
            return wrong("Param numeric constraints require numeric value types.");
        }
        let mut add = |name: &str, value: Option<Value>| {
            if let Some(value) = value {
                schema.insert(name.to_owned(), value);
            }
        };
        add("description", self.description.clone().map(Value::String));
        add("default", self.default.clone());
        add("minimum", self.minimum.clone());
        add("maximum", self.maximum.clone());
        self.add_lengths(&mut schema, &types)?;
        Ok(Value::Object(schema))
    }

    fn check_limits(&self) -> Result<()> {
        for (name, limit) in [("minimum", &self.minimum), ("maximum", &self.maximum)] {
            if limit.as_ref().is_some_and(|limit| !limit.is_number()) {
                return wrong(format!("Param {name} must be a finite number."));
            }
        }
        if let (Some(Value::Number(minimum)), Some(Value::Number(maximum))) =
            (&self.minimum, &self.maximum)
            && compare_numbers(minimum, maximum) == Ordering::Greater
        {
            return wrong("Param minimum cannot exceed maximum.");
        }
        if let (Some(minimum), Some(maximum)) = (self.min_length, self.max_length)
            && minimum > maximum
        {
            return wrong("Param min_length cannot exceed max_length.");
        }
        Ok(())
    }

    /// A length belongs to the one type that has a length. With null as a second type it goes into the variant.
    fn add_lengths(&self, schema: &mut Map<String, Value>, types: &[&str]) -> Result<()> {
        if self.min_length.is_none() && self.max_length.is_none() {
            return Ok(());
        }
        let [ty] = types else {
            return wrong("Param length constraints require one string, array, or object type.");
        };
        let suffix = match *ty {
            "string" => "Length",
            "array" => "Items",
            "object" => "Properties",
            _ => {
                return wrong("Param length constraints require a string, array, or object type.");
            }
        };
        let target = if schema.get("type").and_then(Value::as_str) == Some(*ty) {
            Some(schema)
        } else {
            let variants = schema.get_mut("anyOf").and_then(Value::as_array_mut);
            let mut variants = variants
                .into_iter()
                .flatten()
                .filter_map(Value::as_object_mut);
            variants.find(|variant| variant.get("type").and_then(Value::as_str) == Some(*ty))
        };
        if let Some(target) = target {
            for (prefix, length) in [("min", self.min_length), ("max", self.max_length)] {
                if let Some(length) = length {
                    target.insert(format!("{prefix}{suffix}"), length.into());
                }
            }
        }
        Ok(())
    }

    /// Checks a value of the model.
    pub(crate) fn check_value(&self, value: &Value) -> Result<()> {
        check_size(value)?;
        let name = &self.name;
        if !self.ty.accepts(value) {
            let types = self.ty.json_types().join(" or ");
            return Err(Error::new(
                ErrorKind::InvalidType,
                format!("Search parameter '{name}' does not match {types}."),
            ));
        }
        if let Value::Number(number) = value {
            if let Some(Value::Number(minimum)) = &self.minimum
                && compare_numbers(number, minimum) == Ordering::Less
            {
                return wrong(format!(
                    "Search parameter '{name}' must be at least {minimum}."
                ));
            }
            if let Some(Value::Number(maximum)) = &self.maximum
                && compare_numbers(number, maximum) == Ordering::Greater
            {
                return wrong(format!(
                    "Search parameter '{name}' must be at most {maximum}."
                ));
            }
        }
        let length = match value {
            Value::String(text) => text.chars().count(),
            Value::Array(items) => items.len(),
            Value::Object(map) => map.len(),
            _ => return Ok(()),
        };
        if let Some(minimum) = self.min_length
            && length < minimum
        {
            return wrong(format!(
                "Search parameter '{name}' is shorter than {minimum}."
            ));
        }
        if let Some(maximum) = self.max_length
            && length > maximum
        {
            return wrong(format!(
                "Search parameter '{name}' is longer than {maximum}."
            ));
        }
        Ok(())
    }

    /// The default must be a value that the model could give too.
    pub(crate) fn check_default(&self) -> Result<()> {
        let default = self.default.as_ref();
        default.map_or(Ok(()), |default| self.check_value(default))
    }

    /// The value for one call. `None`: the condition goes away.
    pub(crate) fn resolve(&self, arguments: &JsonMap) -> Result<Option<Value>> {
        let value = match (arguments.get(&self.name), &self.default) {
            (Some(value), _) | (None, Some(value)) => value,
            (None, None) if self.required => {
                return Err(Error::new(
                    ErrorKind::InvalidArguments,
                    format!("Missing required search parameter '{}'.", self.name),
                ));
            }
            (None, None) => return Ok(None),
        };
        Ok((!self.omit_if_null || !value.is_null()).then(|| value.clone()))
    }
}

fn wrong<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::InvalidValue, message))
}

/// A value of a model can be big. This limit is before all other work with it.
fn check_size(value: &Value) -> Result<()> {
    fn visit(value: &Value, depth: usize, nodes: &mut usize) -> Result<()> {
        *nodes += 1;
        if *nodes > MAX_NODES {
            return wrong(format!(
                "Search parameter values cannot contain more than {MAX_NODES} nodes."
            ));
        }
        if depth > MAX_DEPTH {
            return wrong(format!(
                "Search parameter values cannot exceed a depth of {MAX_DEPTH}."
            ));
        }
        match value {
            Value::Array(items) => {
                let mut items = items.iter();
                items.try_for_each(|item| visit(item, depth + 1, nodes))
            }
            Value::Object(map) => {
                let mut values = map.values();
                values.try_for_each(|item| visit(item, depth + 1, nodes))
            }
            _ => Ok(()),
        }
    }
    visit(value, 0, &mut 0)
}
