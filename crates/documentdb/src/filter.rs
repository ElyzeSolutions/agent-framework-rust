//! Filters in the query language of the service.
//!
//! A query is data and no text, and each value stands behind an operator. So a text never becomes a part of the language.

use agent_framework_mongodb::driver::{
    LARGEST_DOCUMENT, name_of, plain_bson, refuse_objects, to_bson,
};
use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::FieldType;
use agent_framework_vectors::store::{Condition, FieldCondition, Test};
use serde_json::Value;

use crate::mongodb::bson::raw::RawDocumentBuf;
use crate::mongodb::bson::{Bson, Document, doc};
use crate::{STORE, unsupported, wrong};

/// The query for a condition.
pub(crate) fn translate(condition: &Condition) -> Result<Document> {
    let query = group(condition)?;
    let bytes = RawDocumentBuf::try_from(&query).map_err(|error| {
        let text = "Azure DocumentDB filters must be BSON encodable.";
        Error::new(ErrorKind::InvalidValue, text).with_source(error)
    })?;
    if bytes.as_bytes().len() > LARGEST_DOCUMENT {
        return wrong(format!(
            "Azure DocumentDB filters cannot exceed {LARGEST_DOCUMENT} encoded BSON bytes."
        ));
    }
    Ok(query)
}

fn group(condition: &Condition) -> Result<Document> {
    let all = |parts: &[Condition]| {
        let parts = parts.iter().map(group);
        parts.collect::<Result<Vec<_>>>()
    };
    Ok(match condition {
        Condition::And(parts) => doc! { "$and": all(parts)? },
        Condition::Or(parts) => doc! { "$or": all(parts)? },
        Condition::Not(part) => doc! { "$nor": [group(part)?] },
        Condition::Field(condition) => Place::new(condition)?.translate(&condition.test)?,
    })
}

fn never() -> Document {
    doc! { "_id": { "$exists": false } }
}

/// Where a test looks.
struct Place<'a> {
    name: &'a str,
    ty: &'a FieldType,
    item: &'a FieldType,
}

impl<'a> Place<'a> {
    fn new(condition: &'a FieldCondition) -> Result<Self> {
        if !condition.path.is_empty() {
            return unsupported(
                "Azure DocumentDB filters support declared top-level logical fields only.",
            );
        }
        let Some(field) = &condition.field else {
            return wrong(format!(
                "Unknown Azure DocumentDB field '{}'.",
                condition.name
            ));
        };
        if field.as_vector().is_some() {
            return unsupported(
                "Azure DocumentDB portable filters do not operate on vector fields.",
            );
        }
        let ty = condition.ty();
        if !can_compare(ty) {
            return unsupported(format!(
                "Azure DocumentDB filters do not compare field '{}' of the type '{ty}'.",
                field.name()
            ));
        }
        if !field.is_key() && !field.is_indexed() {
            return unsupported(format!(
                "Azure DocumentDB filter field '{}' must be indexed.",
                field.name()
            ));
        }
        Ok(Self {
            name: name_of(field),
            ty,
            item: condition.item_type(),
        })
    }

    fn is_list(&self) -> bool {
        matches!(self.ty, FieldType::List(_))
    }

    fn test(&self, test: Document) -> Document {
        doc! { self.name: test }
    }

    fn exists(&self) -> Document {
        self.test(doc! { "$exists": true })
    }

    /// The list has this item. Without it, a test of a list looks at the whole list and at its items.
    fn has(&self, test: Document) -> Document {
        self.test(doc! { "$elemMatch": test })
    }

    fn null(&self) -> Document {
        let mut all = vec![self.exists(), self.test(doc! { "$eq": Bson::Null })];
        if self.is_list() {
            // A list with a null in it is not null.
            all.push(doc! { "$nor": [self.has(doc! { "$eq": Bson::Null })] });
        }
        doc! { "$and": all }
    }

    fn not_null(&self) -> Vec<Document> {
        let mut test = self.test(doc! { "$ne": Bson::Null });
        if self.is_list() {
            test = doc! { "$or": [test, self.has(doc! { "$eq": Bson::Null })] };
        }
        vec![self.exists(), test]
    }

    /// A value to compare with. `None`: it is of another type, so it is never equal.
    fn operand(&self, value: &Value) -> Result<Option<Bson>> {
        refuse_objects(STORE, value)?;
        match self.ty {
            // The service compares all numbers with each other.
            FieldType::Integer | FieldType::Float if value.is_number() => {
                plain_bson(value).map(Some)
            }
            ty => to_bson(value, ty),
        }
    }

    fn ordered(&self, value: &Value) -> Result<Bson> {
        use FieldType::{DateTime, Float, Integer, Text};
        if !matches!(self.ty, Text | Integer | Float | DateTime) {
            return unsupported(format!(
                "Ordered Azure DocumentDB filters do not support declared type '{}'.",
                self.ty
            ));
        }
        let operand = self.operand(value)?.filter(|value| *value != Bson::Null);
        operand.ok_or_else(|| {
            let text = format!(
                "Ordered filter operand does not match field '{}'.",
                self.name
            );
            Error::new(ErrorKind::InvalidType, text)
        })
    }

    fn compare(&self, parts: &[(&str, &Value)]) -> Result<Document> {
        let mut test = Document::new();
        for (operator, value) in parts {
            test.insert(*operator, self.ordered(value)?);
        }
        Ok(self.test(test))
    }

    fn equal(&self, value: &Value) -> Result<Document> {
        let Some(value) = self.operand(value)? else {
            return Ok(never());
        };
        if value == Bson::Null {
            return Ok(self.null());
        }
        let equal = self.test(doc! { "$eq": &value });
        if !self.can_nest() {
            return Ok(equal);
        }
        let inside = self.has(doc! { "$eq": value });
        Ok(doc! { "$and": [equal, { "$nor": [inside] }] })
    }

    /// The items of the list can be lists.
    fn can_nest(&self) -> bool {
        self.is_list() && (matches!(self.item, FieldType::List(_)) || !can_compare(self.item))
    }

    fn other(&self, value: &Value) -> Result<Document> {
        let Some(operand) = self.operand(value)? else {
            return Ok(self.exists());
        };
        if operand == Bson::Null {
            return Ok(doc! { "$and": self.not_null() });
        }
        let other = if self.can_nest() {
            doc! { "$nor": [self.equal(value)?] }
        } else {
            self.test(doc! { "$ne": operand })
        };
        Ok(doc! { "$and": [self.exists(), other] })
    }

    /// Null is never one of the values, and never none of them.
    fn members(&self, values: &[Value]) -> Result<Vec<Bson>> {
        if self.is_list() {
            return unsupported(
                "Use contains, contains_any, or contains_all for Azure DocumentDB list fields.",
            );
        }
        let mut members = Vec::with_capacity(values.len());
        for value in values {
            members.extend(self.operand(value)?.filter(|value| *value != Bson::Null));
        }
        Ok(members)
    }

    fn items(&self, values: &[Value]) -> Result<Vec<Bson>> {
        if !self.is_list() {
            return Err(Error::new(
                ErrorKind::InvalidType,
                "Azure DocumentDB collection membership requires a declared list field.",
            ));
        }
        let item = |value: &Value| {
            if value.is_array() || value.is_object() {
                return unsupported(
                    "Nested collection membership is not supported by Azure DocumentDB filters.",
                );
            }
            match to_bson(value, self.item)? {
                Some(value) => Ok(value),
                None => plain_bson(value),
            }
        };
        values.iter().map(item).collect()
    }

    fn has_any(&self, values: &[Value]) -> Result<Document> {
        let items = self.items(values)?;
        if items.is_empty() {
            return Ok(never());
        }
        let has_null = items.contains(&Bson::Null);
        let test = doc! { "$in": items };
        // Without the list around it, null also fits a record without the field.
        Ok(if has_null {
            self.has(test)
        } else {
            self.test(test)
        })
    }

    fn has_all(&self, values: &[Value]) -> Result<Document> {
        let (nulls, items): (Vec<_>, Vec<_>) = self
            .items(values)?
            .into_iter()
            .partition(|item| *item == Bson::Null);
        let mut all = Vec::new();
        if !items.is_empty() {
            all.push(self.test(doc! { "$all": items }));
        }
        if !nulls.is_empty() {
            all.push(self.has(doc! { "$eq": Bson::Null }));
        }
        if all.is_empty() {
            all = self.not_null();
        }
        Ok(match (all.pop(), all.is_empty()) {
            (Some(only), true) => only,
            (last, _) => {
                all.extend(last);
                doc! { "$and": all }
            }
        })
    }

    fn translate(&self, test: &Test) -> Result<Document> {
        Ok(match test {
            Test::Exists => self.exists(),
            Test::IsNull => self.null(),
            Test::IsNotNull => doc! { "$and": self.not_null() },
            Test::Eq(value) => self.equal(value)?,
            Test::Ne(value) => self.other(value)?,
            Test::Gt(value) => self.compare(&[("$gt", value)])?,
            Test::Gte(value) => self.compare(&[("$gte", value)])?,
            Test::Lt(value) => self.compare(&[("$lt", value)])?,
            Test::Lte(value) => self.compare(&[("$lte", value)])?,
            Test::Between(from, to) => self.compare(&[("$gte", from), ("$lte", to)])?,
            Test::In(values) => {
                let members = self.members(values)?;
                if members.is_empty() {
                    never()
                } else {
                    self.test(doc! { "$in": members })
                }
            }
            Test::NotIn(values) => {
                let members = self.members(values)?;
                let mut all = self.not_null();
                if !members.is_empty() {
                    all.push(self.test(doc! { "$nin": members }));
                }
                doc! { "$and": all }
            }
            Test::Contains(value) => self.has_any(std::slice::from_ref(value))?,
            Test::ContainsAny(values) => self.has_any(values)?,
            Test::ContainsAll(values) => self.has_all(values)?,
            // A pattern or a search for words is not the same as a part of a text.
            test => return Err(test.unsupported(STORE)),
        })
    }
}

/// The types with a meaning for the service. The others are texts for it.
fn can_compare(ty: &FieldType) -> bool {
    use FieldType::{Bool, Bytes, DateTime, Float, Integer, List, Text};
    matches!(
        ty,
        Text | Integer | Float | Bool | Bytes | DateTime | List(_)
    )
}
