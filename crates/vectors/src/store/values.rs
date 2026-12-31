//! What several stores check before they write.

use std::io;

use agent_framework_types::{Error, ErrorKind, Result};
use serde::Serialize;
use serde_json::Value;

use crate::Vector;
use crate::definition::FieldType;

/// The numbers that a vector field of a database can hold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumberRange {
    /// The smallest number.
    pub smallest: f64,
    /// The biggest number.
    pub biggest: f64,
    /// Only whole numbers.
    pub is_whole: bool,
}

impl NumberRange {
    /// 32 bit floats.
    pub const FLOAT32: Self = Self {
        smallest: f32::MIN as f64,
        biggest: f32::MAX as f64,
        is_whole: false,
    };
    /// 8 bit integers.
    pub const INT8: Self = Self::whole(i8::MIN as f64, i8::MAX as f64);
    /// 8 bit integers without a sign.
    pub const UINT8: Self = Self::whole(u8::MIN as f64, u8::MAX as f64);

    /// Whole numbers between two limits.
    #[must_use]
    pub const fn whole(smallest: f64, biggest: f64) -> Self {
        Self {
            smallest,
            biggest,
            is_whole: true,
        }
    }

    /// Checks each number of a vector and gives the JSON list. The whole number `1.0` becomes `1` in a field for whole numbers.
    ///
    /// # Errors
    ///
    /// The vector is not a list of numbers, or a number does not fit. `store` is the name in the message.
    pub fn encode(&self, vector: &Vector, store: &str) -> Result<Value> {
        let Some(numbers) = vector.to_f64() else {
            return Err(Error::new(
                ErrorKind::InvalidType,
                format!(
                    "{store} vectors must be dense numeric sequences, not source text, binary or sparse data."
                ),
            ));
        };
        let (smallest, biggest) = (self.smallest, self.biggest);
        // A number that is not a number is in no range.
        let fits = |number: &f64| (smallest..=biggest).contains(number);
        if !numbers.iter().all(fits) {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!("{store} vector values must be finite and within [{smallest}, {biggest}]."),
            ));
        }
        if !self.is_whole {
            return Ok(vector.to_json());
        }
        if numbers.iter().any(|number| number.fract() != 0.0) {
            return Err(Error::new(
                ErrorKind::InvalidType,
                format!("This {store} vector field takes only whole numbers."),
            ));
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the numbers are whole and in the range of a small integer"
        )]
        let whole = numbers.iter().map(|number| *number as i64);
        Ok(whole.collect())
    }
}

/// True when a value has the JSON form of this type. Null fits each type. A list is not opened.
#[must_use]
pub fn has_type(value: &Value, ty: &FieldType) -> bool {
    match ty {
        _ if value.is_null() => true,
        FieldType::Json => true,
        FieldType::Integer => value.is_i64() || value.is_u64(),
        FieldType::Float => value.is_number(),
        FieldType::Bool => value.is_boolean(),
        FieldType::List(_) => value.is_array(),
        FieldType::Uuid => value
            .as_str()
            .is_some_and(|text| uuid::Uuid::parse_str(text).is_ok()),
        _ => value.is_string(),
    }
}

/// Counts the bytes that a value needs as JSON, without a copy of it.
///
/// # Errors
///
/// The value has no JSON form.
pub fn json_length(value: &impl Serialize) -> Result<usize> {
    struct Counter(usize);
    impl io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, value)?;
    Ok(counter.0)
}
