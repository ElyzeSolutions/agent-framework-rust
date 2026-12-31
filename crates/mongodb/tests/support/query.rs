//! Finds documents with the query language.

use std::cmp::Ordering;

use mongodb::bson::{Bson, Document};

use super::expression;
use super::order::{compare, equal, same_kind};

type Fits = Result<bool, String>;

/// True when the query fits the document.
pub fn fits(query: &Document, document: &Document) -> Fits {
    for (name, test) in query {
        let fits = match name.as_str() {
            "$expr" => expression::fits(test, document)?,
            "$and" => count(test, document)? == group(test)?.len(),
            "$or" => count(test, document)? > 0,
            "$nor" => count(test, document)? == 0,
            name if name.starts_with('$') || name.contains('.') => {
                return Err(format!("the fake server does not know {name}"));
            }
            name => field(document.get(name), test)?,
        };
        if !fits {
            return Ok(false);
        }
    }
    Ok(true)
}

fn group(test: &Bson) -> Result<&Vec<Bson>, String> {
    let parts = test.as_array().filter(|parts| !parts.is_empty());
    parts.ok_or_else(|| "a group needs a list that is not empty".to_owned())
}

fn count(test: &Bson, document: &Document) -> Result<usize, String> {
    let mut count = 0;
    for part in group(test)? {
        let part = part.as_document().ok_or("a part must be a document")?;
        count += usize::from(fits(part, document)?);
    }
    Ok(count)
}

/// The value itself, and each item of a list.
fn candidates(value: Option<&Bson>) -> Vec<&Bson> {
    let items = value.and_then(Bson::as_array).into_iter().flatten();
    value.into_iter().chain(items).collect()
}

fn is_equal(value: Option<&Bson>, wanted: &Bson) -> bool {
    if value.is_none() {
        return *wanted == Bson::Null;
    }
    candidates(value).iter().any(|value| equal(value, wanted))
}

fn is_one_of(value: Option<&Bson>, wanted: &Bson) -> Fits {
    let wanted = wanted.as_array().ok_or("$in needs an array")?;
    Ok(wanted.iter().any(|wanted| is_equal(value, wanted)))
}

fn field(value: Option<&Bson>, test: &Bson) -> Fits {
    let Some(test) = test.as_document() else {
        return Ok(is_equal(value, test));
    };
    for (operator, wanted) in test {
        // Only values of the same kind have an order.
        let ordered = |fits: fn(Ordering) -> bool| {
            let mut values = candidates(value).into_iter();
            values.any(|value| same_kind(value, wanted) && fits(compare(Some(value), Some(wanted))))
        };
        let fits = match operator.as_str() {
            "$eq" => is_equal(value, wanted),
            "$ne" => !is_equal(value, wanted),
            "$in" => is_one_of(value, wanted)?,
            "$nin" => !is_one_of(value, wanted)?,
            "$gt" => ordered(Ordering::is_gt),
            "$gte" => ordered(Ordering::is_ge),
            "$lt" => ordered(Ordering::is_lt),
            "$lte" => ordered(Ordering::is_le),
            "$exists" => value.is_some() == (*wanted == Bson::Boolean(true)),
            "$all" => {
                let wanted = wanted.as_array().ok_or("$all needs an array")?;
                !wanted.is_empty() && wanted.iter().all(|wanted| is_equal(value, wanted))
            }
            "$elemMatch" => {
                let mut found = false;
                for item in value.and_then(Bson::as_array).into_iter().flatten() {
                    found |= item_fits(item, wanted)?;
                }
                found
            }
            other => return Err(format!("the fake server does not know {other}")),
        };
        if !fits {
            return Ok(false);
        }
    }
    Ok(true)
}

/// An item of a list is one value: a list in the list is not opened.
fn item_fits(item: &Bson, test: &Bson) -> Fits {
    let test = test.as_document().ok_or("$elemMatch needs a document")?;
    for (operator, wanted) in test {
        let fits = match operator.as_str() {
            "$eq" => equal(item, wanted),
            "$in" => {
                let wanted = wanted.as_array().ok_or("$in needs an array")?;
                wanted.iter().any(|wanted| equal(item, wanted))
            }
            other => return Err(format!("the fake server does not know {other} for an item")),
        };
        if !fits {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn sort(documents: &mut [Document], order: &Document) {
    documents.sort_by(|left, right| {
        let orders = order.iter().map(|(name, direction)| {
            let order = compare(left.get(name), right.get(name));
            if *direction == Bson::Int32(-1) {
                order.reverse()
            } else {
                order
            }
        });
        orders.fold(Ordering::Equal, Ordering::then)
    });
}

/// Takes fields away, or leaves only some of them. `score` stands for each `$meta`.
pub fn project(document: &Document, projection: &Document, score: Option<f64>) -> Document {
    let is_kept = |value: &Bson| !matches!(value, Bson::Int32(0));
    let only: Vec<_> = projection.iter().filter(|(_, it)| is_kept(it)).collect();
    if only.is_empty() {
        let fields = document.iter();
        let fields = fields.filter(|(name, _)| !projection.contains_key(name.as_str()));
        return fields
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
    }
    let mut kept = Document::new();
    for (name, value) in only {
        let value = match value {
            Bson::Document(_) => score.map(Bson::Double),
            _ => document.get(name).cloned(),
        };
        if let Some(value) = value {
            kept.insert(name.clone(), value);
        }
    }
    kept
}
