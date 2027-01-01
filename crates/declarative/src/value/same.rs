//! Finds equal values in a long table without comparing each one with each other one.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

use super::Value;

/// A value as a key. Two keys are equal when the values are: `1` and `1.0`, or records with the same entries in another order.
pub(crate) struct Same<'v>(pub(crate) &'v Value);

/// Numbers are equal when their keys are. The comparison of a formula is not enough: a floating point number can be equal to two
/// different decimals.
impl PartialEq for Same<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self.0, other.0) {
            (Value::Number(one), Value::Number(other)) => one.key() == other.key(),
            (Value::Record(one), Value::Record(other)) => {
                one.iter().count() == other.iter().count()
                    && one.iter().all(|(name, value)| {
                        let other = other.get(name);
                        other.is_some_and(|other| Same(value) == Same(other))
                    })
            }
            (Value::Table(one), Value::Table(other)) => {
                one.iter().map(Same).eq(other.iter().map(Same))
            }
            (one, other) => one == other,
        }
    }
}

impl Eq for Same<'_> {}

impl Hash for Same<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self.0).hash(state);
        match self.0 {
            Value::Blank => {}
            Value::Boolean(value) => value.hash(state),
            Value::Number(number) => number.key().hash(state),
            Value::Text(text) => text.hash(state),
            Value::Record(record) => {
                let sum = record.iter().fold(0_u64, |sum, (name, value)| {
                    let mut entry = DefaultHasher::new();
                    (name, Same(value)).hash(&mut entry);
                    sum.wrapping_add(entry.finish())
                });
                sum.hash(state);
            }
            Value::Table(rows) => {
                rows.len().hash(state);
                for row in rows {
                    Same(row).hash(state);
                }
            }
        }
    }
}

/// The values in order, each one only once.
pub(crate) fn without_doubles(values: Vec<Value>) -> Vec<Value> {
    let mut known = HashSet::with_capacity(values.len());
    let is_new: Vec<bool> = values
        .iter()
        .map(|value| known.insert(Same(value)))
        .collect();
    let values = values.into_iter().zip(is_new);
    values
        .filter_map(|(value, is_new)| is_new.then_some(value))
        .collect()
}
