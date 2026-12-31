//! Filters in the language of the service, `OData`.
//!
//! A filter is a text here. A name comes only from the definition, and the store has checked its letters. A value becomes a literal in
//! exactly one place, [`literal`].

use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::store::{Condition, FieldCondition, ProviderValue, Test};
use serde_json::Value;

use crate::field::{BOOL, DATE_TIME, NUMBERS, TEXT, TEXTS};
use crate::index::Schema;

const NEVER: &str = "false";
const MATCH: &str = "azure_ai_search.match";

fn unsupported<T>(text: impl Into<String>) -> Result<T> {
    Err(Error::new(ErrorKind::Unsupported, text))
}

fn wrong<T>(kind: ErrorKind, text: impl Into<String>) -> Result<T> {
    Err(Error::new(kind, text))
}

/// The filter of a request.
pub(crate) fn translate(condition: &Condition, schema: &Schema) -> Result<String> {
    let all = |parts: &[Condition], word: &str| {
        let parts = parts.iter().map(|part| translate(part, schema));
        let parts = parts.collect::<Result<Vec<_>>>()?;
        Ok(format!("({})", parts.join(word)))
    };
    match condition {
        Condition::And(parts) => all(parts, " and "),
        Condition::Or(parts) => all(parts, " or "),
        Condition::Not(part) => Ok(format!("not ({})", translate(part, schema)?)),
        Condition::Field(condition) => field(condition, schema),
    }
}

/// A text between quotes. A quote inside of it is written two times: this is the only letter with a meaning.
pub(crate) fn text_literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn literal(value: &Value) -> Result<String> {
    match value {
        Value::String(text) => Ok(text_literal(text)),
        Value::Bool(value) => Ok(value.to_string()),
        Value::Number(value) => Ok(value.to_string()),
        _ => wrong(
            ErrorKind::InvalidType,
            "Azure AI Search filters require text, boolean or finite numeric values.",
        ),
    }
}

/// Compares a field with a value. An equality with a value of another type is never true.
fn compare(name: &str, operator: &str, value: &Value, edm: &str) -> Result<String> {
    if value.is_null() {
        return unsupported(
            "Azure AI Search cannot distinguish missing fields from explicit nulls.",
        );
    }
    let fits = match edm {
        TEXT => value.is_string(),
        BOOL => value.is_boolean(),
        edm => NUMBERS.contains(&edm) && value.is_number(),
    };
    if !fits {
        if operator == "eq" && !value.is_array() && !value.is_object() {
            return Ok(NEVER.to_owned());
        }
        return wrong(
            ErrorKind::InvalidType,
            "The filter value does not fit the type of the Azure AI Search field.",
        );
    }
    if operator != "eq" && !NUMBERS.contains(&edm) {
        return unsupported(
            "Azure AI Search only supports portable ordered comparisons on numeric fields.",
        );
    }
    Ok(format!("{name} {operator} {}", literal(value)?))
}

fn has_item(name: &str, values: &[Value], word: &str) -> Result<String> {
    let parts = values.iter().map(|value| {
        let part = compare("v", "eq", value, TEXT)?;
        Ok(if part == NEVER {
            part
        } else {
            format!("{name}/any(v: {part})")
        })
    });
    let parts = parts.collect::<Result<Vec<_>>>()?;
    Ok(format!("({})", parts.join(word)))
}

fn field(condition: &FieldCondition, schema: &Schema) -> Result<String> {
    let known = condition
        .field
        .as_ref()
        .filter(|_| condition.path.is_empty());
    let known = known.and_then(|field| Some((field, schema.field(field.storage_name())?)));
    let Some((known, place)) = known else {
        return unsupported("Azure AI Search does not support nested portable field paths.");
    };
    let (name, edm) = (place.name.as_str(), place.edm.as_str());
    if let Test::Provider { operator, value } = &condition.test {
        if operator != MATCH {
            return unsupported(format!(
                "Azure AI Search does not support filter operator '{operator}'."
            ));
        }
        return match value {
            ProviderValue::Json(Value::String(text)) if known.is_full_text_indexed() => {
                Ok(format!(
                    "search.ismatch({}, {}, 'simple', 'any')",
                    text_literal(text),
                    text_literal(name)
                ))
            }
            _ => wrong(
                ErrorKind::InvalidValue,
                format!("{MATCH} requires a full-text-indexed text field and a text."),
            ),
        };
    }
    if !known.is_key() && !known.is_indexed() {
        return wrong(
            ErrorKind::InvalidValue,
            format!(
                "Field '{}' must be indexed: Azure AI Search filters only filterable fields.",
                known.name()
            ),
        );
    }
    match &condition.test {
        Test::Exists | Test::IsNull | Test::IsNotNull | Test::Ne(_) => {
            return unsupported(format!(
                "'{}' cannot keep the difference between missing and null in Azure AI Search. A negated filter works, and also fits records without the field.",
                condition.test.operator()
            ));
        }
        Test::StartsWith(_) | Test::EndsWith(_) | Test::ContainsText(_) => {
            return unsupported(format!(
                "Azure AI Search cannot implement literal '{}'. Use {MATCH} for a search of words.",
                condition.test.operator()
            ));
        }
        _ if edm == DATE_TIME => {
            return unsupported("Azure AI Search has no portable date comparisons here.");
        }
        _ => {}
    }
    if let Test::Contains(_) | Test::ContainsAny(_) | Test::ContainsAll(_) = &condition.test {
        if edm != TEXTS {
            return unsupported(
                "Portable collection membership supports only text collection fields.",
            );
        }
    } else if edm.starts_with("Collection(") {
        return unsupported(
            "Azure AI Search collection fields support membership, not scalar comparisons.",
        );
    }
    let one_of = |values: &[Value]| {
        if values.is_empty() {
            return Ok(NEVER.to_owned());
        }
        let parts = values.iter().map(|value| compare(name, "eq", value, edm));
        Ok(format!(
            "({})",
            parts.collect::<Result<Vec<_>>>()?.join(" or ")
        ))
    };
    match &condition.test {
        Test::Eq(value) => compare(name, "eq", value, edm),
        Test::Gt(value) => compare(name, "gt", value, edm),
        Test::Gte(value) => compare(name, "ge", value, edm),
        Test::Lt(value) => compare(name, "lt", value, edm),
        Test::Lte(value) => compare(name, "le", value, edm),
        Test::Between(from, to) => Ok(format!(
            "({} and {})",
            compare(name, "ge", from, edm)?,
            compare(name, "le", to, edm)?
        )),
        Test::In(values) => one_of(values),
        Test::NotIn(values) => Ok(format!("({name} ne null and not ({}))", one_of(values)?)),
        Test::Contains(value) => has_item(name, std::slice::from_ref(value), " or "),
        Test::ContainsAny(values) if values.is_empty() => Ok(NEVER.to_owned()),
        Test::ContainsAny(values) => has_item(name, values, " or "),
        Test::ContainsAll(values) if values.is_empty() => unsupported(
            "Empty contains_all cannot distinguish an absent collection from an empty one.",
        ),
        Test::ContainsAll(values) => has_item(name, values, " and "),
        test => Err(test.unsupported(crate::STORE)),
    }
}
