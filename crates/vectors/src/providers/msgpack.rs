//! Writes JSON as `MessagePack`. The history needs only this direction.

use serde_json::Value;

/// The `MessagePack` form of a JSON value.
pub(super) fn write(value: &Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    add(value, &mut bytes);
    bytes
}

fn add(value: &Value, bytes: &mut Vec<u8>) {
    match value {
        Value::Null => bytes.push(0xc0),
        Value::Bool(value) => bytes.push(if *value { 0xc3 } else { 0xc2 }),
        Value::Number(number) => {
            if let Some(whole) = number.as_u64() {
                add_whole(whole, bytes);
            } else if let Some(whole) = number.as_i64() {
                add_negative(whole, bytes);
            } else {
                bytes.push(0xcb);
                bytes.extend(number.as_f64().unwrap_or_default().to_be_bytes());
            }
        }
        Value::String(text) => {
            match u8::try_from(text.len()) {
                Ok(length @ 0..32) => bytes.push(0xa0 | length),
                Ok(length) => bytes.extend([0xd9, length]),
                Err(_) => add_length(text.len(), 0xda, bytes),
            }
            bytes.extend(text.as_bytes());
        }
        Value::Array(items) => {
            match u8::try_from(items.len()) {
                Ok(length @ 0..16) => bytes.push(0x90 | length),
                _ => add_length(items.len(), 0xdc, bytes),
            }
            for item in items {
                add(item, bytes);
            }
        }
        Value::Object(map) => {
            match u8::try_from(map.len()) {
                Ok(length @ 0..16) => bytes.push(0x80 | length),
                _ => add_length(map.len(), 0xde, bytes),
            }
            for (key, value) in map {
                add(&Value::String(key.clone()), bytes);
                add(value, bytes);
            }
        }
    }
}

/// A length of 16 bits, or of 32 bits with the next mark. The format has no longer ones, and a message never gets there.
fn add_length(length: usize, mark: u8, bytes: &mut Vec<u8>) {
    if let Ok(length) = u16::try_from(length) {
        bytes.push(mark);
        bytes.extend(length.to_be_bytes());
    } else {
        bytes.push(mark + 1);
        bytes.extend(u32::try_from(length).unwrap_or(u32::MAX).to_be_bytes());
    }
}

fn add_whole(value: u64, bytes: &mut Vec<u8>) {
    if let Ok(value) = u8::try_from(value) {
        if value >= 0x80 {
            bytes.push(0xcc);
        }
        bytes.push(value);
    } else if let Ok(value) = u16::try_from(value) {
        bytes.push(0xcd);
        bytes.extend(value.to_be_bytes());
    } else if let Ok(value) = u32::try_from(value) {
        bytes.push(0xce);
        bytes.extend(value.to_be_bytes());
    } else {
        bytes.push(0xcf);
        bytes.extend(value.to_be_bytes());
    }
}

fn add_negative(value: i64, bytes: &mut Vec<u8>) {
    if let Ok(value) = i8::try_from(value) {
        if value < -32 {
            bytes.push(0xd0);
        }
        bytes.extend(value.to_be_bytes());
    } else if let Ok(value) = i16::try_from(value) {
        bytes.push(0xd1);
        bytes.extend(value.to_be_bytes());
    } else if let Ok(value) = i32::try_from(value) {
        bytes.push(0xd2);
        bytes.extend(value.to_be_bytes());
    } else {
        bytes.push(0xd3);
        bytes.extend(value.to_be_bytes());
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn writes_the_shortest_form() {
        // The bytes come from `msgspec.msgpack.encode` of Python.
        assert_eq!(write(&json!([null, true, false])), [0x93, 0xc0, 0xc3, 0xc2]);
        assert_eq!(
            write(&json!([127, 128, 256])),
            [0x93, 0x7f, 0xcc, 0x80, 0xcd, 1, 0]
        );
        assert_eq!(
            write(&json!([-1, -33, -129])),
            [0x93, 0xff, 0xd0, 0xdf, 0xd1, 0xff, 0x7f]
        );
        assert_eq!(
            write(&json!({"a": 1.5})),
            [0x81, 0xa1, b'a', 0xcb, 0x3f, 0xf8, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(write(&json!("x".repeat(40)))[..3], [0xd9, 40, b'x']);
        assert_eq!(write(&json!("x".repeat(300)))[..4], [0xda, 1, 44, b'x']);
        assert_eq!(write(&json!(vec![0; 20]))[..4], [0xdc, 0, 20, 0]);
    }
}
