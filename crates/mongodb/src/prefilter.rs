//! Filters of a vector search. The vector index knows only some tests, and only on fields that it has.

use agent_framework_types::Result;
use agent_framework_vectors::store::{Condition, FieldCondition, Test};
use mongodb::bson::{Bson, Document, doc};
use serde_json::Value;

use crate::driver::to_bson;
use crate::filter::{field_of, fitting, ordered};
use crate::schema::{ID, can_filter, name_of};
use crate::unsupported;

/// The whole condition.
pub(crate) fn translate(condition: &Condition) -> Result<Document> {
    let all = |parts: &[Condition]| {
        let parts = parts.iter().map(translate);
        parts.collect::<Result<Vec<_>>>()
    };
    match condition {
        Condition::And(parts) => Ok(doc! { "$and": all(parts)? }),
        Condition::Or(parts) => Ok(doc! { "$or": all(parts)? }),
        Condition::Not(_) => {
            unsupported("MongoDB vector prefilters do not support portable NOT semantics.")
        }
        Condition::Field(condition) => field(condition),
    }
}

fn field(condition: &FieldCondition) -> Result<Document> {
    let field = field_of(condition)?;
    if !field.is_key() && !field.is_indexed() {
        return unsupported(format!(
            "MongoDB vector prefilter field '{}' must be indexed.",
            field.name()
        ));
    }
    let (name, ty) = (name_of(field), condition.ty());
    if !can_filter(ty) {
        return unsupported(format!(
            "MongoDB vector prefilters do not support declared type '{ty}'."
        ));
    }
    let is_null = |value: &Value| value.is_null();
    let no_null = || unsupported("MongoDB vector prefilters do not index null values.");
    let ordered = |value| ordered(value, ty, field.name());
    let test = match &condition.test {
        Test::Eq(Value::Null) => return no_null(),
        Test::In(values) if values.iter().any(is_null) => return no_null(),
        Test::Eq(value) => match to_bson(value, ty)? {
            Some(value) => doc! { "$eq": value },
            // Nothing matches.
            None => return Ok(doc! { ID: { "$in": Vec::<Bson>::new() } }),
        },
        Test::In(values) => doc! { "$in": fitting(values, ty)? },
        Test::Gt(value) => doc! { "$gt": ordered(value)? },
        Test::Gte(value) => doc! { "$gte": ordered(value)? },
        Test::Lt(value) => doc! { "$lt": ordered(value)? },
        Test::Lte(value) => doc! { "$lte": ordered(value)? },
        Test::Between(from, to) => doc! { "$gte": ordered(from)?, "$lte": ordered(to)? },
        test => {
            return unsupported(format!(
                "MongoDB vector prefilters do not faithfully support portable operator '{}'.",
                test.operator()
            ));
        }
    };
    Ok(doc! { name: test })
}
