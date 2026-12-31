//! Puts the rows of the parts of a container together.

use std::cmp::Ordering;

use serde_json::Value;

use crate::Rows;

/// What each part must give, so that nothing is missing in the end: every row could be in the same part.
pub(super) fn rows_of_each_part(rows: &Rows) -> Rows {
    Rows {
        skip: rows.skip.map(|_| 0),
        top: rows.top.saturating_add(rows.skip.unwrap_or(0)),
        order: rows.order.clone(),
    }
}

/// Orders the rows of all parts, leaves some out and cuts the rest.
pub(super) fn choose(found: &mut Vec<Value>, rows: &Rows) {
    if let Some(order) = &rows.order {
        // Rows with the same value stay in the order of the parts, so each page has the same order.
        found.sort_by(|a, b| {
            let ordering = compare(a.get(&order.field), b.get(&order.field));
            if order.is_descending {
                ordering.reverse()
            } else {
                ordering
            }
        });
    }
    let count = |number: u64| usize::try_from(number).unwrap_or(usize::MAX);
    let skip = count(rows.skip.unwrap_or(0)).min(found.len());
    found.drain(..skip);
    found.truncate(count(rows.top));
}

/// The order of the service: values of another type stand in groups.
fn compare(a: Option<&Value>, b: Option<&Value>) -> Ordering {
    let group = |value: Option<&Value>| match value {
        None => 0,
        Some(Value::Null) => 1,
        Some(Value::Bool(false)) => 2,
        Some(Value::Bool(true)) => 3,
        Some(Value::Number(_)) => 4,
        Some(Value::String(_)) => 5,
        Some(Value::Array(_)) => 6,
        Some(Value::Object(_)) => 7,
    };
    match (a, b) {
        (Some(Value::String(a)), Some(Value::String(b))) => a.cmp(b),
        // The service keeps each number as a float.
        (Some(Value::Number(a)), Some(Value::Number(b))) => {
            let number = |number: &serde_json::Number| number.as_f64().unwrap_or_default();
            number(a).total_cmp(&number(b))
        }
        _ => group(a).cmp(&group(b)),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::RowOrder;

    fn rows(skip: Option<u64>, top: u64, is_descending: bool) -> Rows {
        let field = "x".to_owned();
        let order = Some(RowOrder {
            field,
            is_descending,
        });
        Rows { skip, top, order }
    }

    #[test]
    fn the_rows_of_all_parts_have_one_order() {
        let all = || {
            let values = [json!("b"), json!(10), json!(null), json!(9.5), json!("a")];
            let mut all: Vec<_> = values.map(|x| json!({ "x": x })).into();
            all.push(json!({}));
            all
        };
        let values = |found: Vec<Value>| {
            let values = found.into_iter().map(|mut row| row["x"].take());
            values.collect::<Vec<_>>()
        };
        let mut up = all();
        choose(&mut up, &rows(Some(1), 4, false));
        assert_eq!(values(up), [json!(null), json!(9.5), json!(10), json!("a")]);
        let mut down = all();
        choose(&mut down, &rows(None, 3, true));
        assert_eq!(values(down), [json!("b"), json!("a"), json!(10)]);
        let mut none = all();
        choose(&mut none, &rows(Some(50), 3, true));
        assert_eq!(none.len(), 0);
    }

    #[test]
    fn each_part_gives_enough_rows() {
        let part = rows_of_each_part(&rows(Some(5), 3, false));
        assert_eq!((part.skip, part.top), (Some(0), 8));
        let part = rows_of_each_part(&rows(None, u64::MAX, false));
        assert_eq!((part.skip, part.top), (None, u64::MAX));
    }
}
