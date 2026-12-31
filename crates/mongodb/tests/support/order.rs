//! The order of all BSON values.

use std::cmp::Ordering;

use mongodb::bson::Bson;

fn rank(value: &Bson) -> u8 {
    match value {
        Bson::Null => 1,
        Bson::Int32(_) | Bson::Int64(_) | Bson::Double(_) => 2,
        Bson::String(_) => 3,
        Bson::Document(_) => 4,
        Bson::Array(_) => 5,
        Bson::Binary(_) => 6,
        Bson::ObjectId(_) => 7,
        Bson::Boolean(_) => 8,
        Bson::DateTime(_) => 9,
        other => panic!("the fake server does not order {other}"),
    }
}

pub fn number(value: &Bson) -> Option<f64> {
    match value {
        Bson::Int32(number) => Some(f64::from(*number)),
        Bson::Int64(number) => Some(*number as f64),
        Bson::Double(number) => Some(*number),
        _ => None,
    }
}

/// `None` is a field that is not there. It comes first.
pub fn compare(left: Option<&Bson>, right: Option<&Bson>) -> Ordering {
    let (left, right) = match (left, right) {
        (None, None) => return Ordering::Equal,
        (None, _) => return Ordering::Less,
        (_, None) => return Ordering::Greater,
        (Some(left), Some(right)) => (left, right),
    };
    match (left, right) {
        (Bson::Int64(left), Bson::Int64(right)) => left.cmp(right),
        (Bson::String(left), Bson::String(right)) => left.as_bytes().cmp(right.as_bytes()),
        (Bson::Boolean(left), Bson::Boolean(right)) => left.cmp(right),
        (Bson::ObjectId(left), Bson::ObjectId(right)) => left.cmp(right),
        (Bson::DateTime(left), Bson::DateTime(right)) => left.cmp(right),
        (Bson::Binary(left), Bson::Binary(right)) => left.bytes.cmp(&right.bytes),
        (Bson::Array(left), Bson::Array(right)) => {
            let pairs = left.iter().zip(right);
            let mut pairs = pairs.map(|(left, right)| compare(Some(left), Some(right)));
            let first = pairs.find(|order| order.is_ne());
            first.unwrap_or_else(|| left.len().cmp(&right.len()))
        }
        (Bson::Document(left), Bson::Document(right)) => {
            // With the order of the names, as the server does it.
            let pairs = left.iter().zip(right.iter());
            let mut pairs = pairs.map(|(left, right)| {
                let names = left.0.cmp(right.0);
                names.then_with(|| compare(Some(left.1), Some(right.1)))
            });
            let first = pairs.find(|order| order.is_ne());
            first.unwrap_or_else(|| left.len().cmp(&right.len()))
        }
        _ => match (number(left), number(right)) {
            (Some(left), Some(right)) => left.total_cmp(&right),
            _ => rank(left).cmp(&rank(right)),
        },
    }
}

pub fn equal(left: &Bson, right: &Bson) -> bool {
    compare(Some(left), Some(right)).is_eq()
}

pub fn same_kind(left: &Bson, right: &Bson) -> bool {
    rank(left) == rank(right)
}
