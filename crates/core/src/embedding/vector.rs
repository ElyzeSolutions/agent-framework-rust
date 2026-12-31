//! The numbers that stand for a text or an image.

use agent_framework_types::{Error, ErrorKind, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Number, Value};

use super::{Bits, Element};

/// A vector, in the number type that it has.
///
/// In JSON it is a plain list of numbers. A record can hold a text in the place of a vector: see [`Vector::source`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Vector {
    /// 32 bit floats, the form of nearly all models.
    F32(Vec<f32>),
    /// 16 bit floats. Rust has no stable type for them, so they are kept as 32 bit floats.
    F16(Vec<f32>),
    /// 64 bit floats.
    F64(Vec<f64>),
    /// 8 bit integers.
    I8(Vec<i8>),
    /// 8 bit integers without a sign.
    U8(Vec<u8>),
    /// Bigger integers.
    I64(Vec<i64>),
    /// Bigger integers without a sign.
    U64(Vec<u64>),
    /// Bits.
    Bits(Bits),
    /// Something that is not a list of numbers: a text to make the vector from, or a form that one store understands, for example a
    /// sparse vector.
    Other(Value),
}

impl Vector {
    /// The text from which an embedding client or the store makes the vector.
    pub fn source(text: impl Into<String>) -> Self {
        Self::Other(Value::String(text.into()))
    }

    /// The number of dimensions. For [`Vector::Other`] nobody knows it.
    #[must_use]
    pub fn dimensions(&self) -> Option<usize> {
        match self {
            Self::Bits(bits) => Some(bits.len()),
            _ => self.dense_len(),
        }
    }

    /// The number of dimensions of a list of numbers. Only these are checked against the definition: how bits are cut is a matter of the
    /// store.
    #[must_use]
    pub fn dense_len(&self) -> Option<usize> {
        match self {
            Self::F32(values) | Self::F16(values) => Some(values.len()),
            Self::F64(values) => Some(values.len()),
            Self::I8(values) => Some(values.len()),
            Self::U8(values) => Some(values.len()),
            Self::I64(values) => Some(values.len()),
            Self::U64(values) => Some(values.len()),
            Self::Bits(_) | Self::Other(_) => None,
        }
    }

    /// The numbers as 32 bit floats. A number can lose digits. `None` for bits, for [`Vector::Other`], and for a finite number that is too
    /// large.
    #[must_use]
    pub fn to_f32(&self) -> Option<Vec<f32>> {
        match self {
            Self::F32(values) | Self::F16(values) => Some(values.clone()),
            _ => self.to_f64()?.into_iter().map(rounded).collect(),
        }
    }

    /// The numbers as 64 bit floats. A very big integer loses digits. `None` for bits and for [`Vector::Other`].
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "the documentation says that digits get lost"
    )]
    pub fn to_f64(&self) -> Option<Vec<f64>> {
        Some(match self {
            Self::F32(values) | Self::F16(values) => {
                values.iter().copied().map(f64::from).collect()
            }
            Self::F64(values) => values.clone(),
            Self::I8(values) => values.iter().copied().map(f64::from).collect(),
            Self::U8(values) => values.iter().copied().map(f64::from).collect(),
            Self::I64(values) => values.iter().map(|value| *value as f64).collect(),
            Self::U64(values) => values.iter().map(|value| *value as f64).collect(),
            Self::Bits(_) | Self::Other(_) => return None,
        })
    }

    /// The JSON form. Bits are a list of bytes.
    #[must_use]
    pub fn to_json(&self) -> Value {
        match self {
            Self::F32(values) | Self::F16(values) => {
                values.iter().map(|value| Value::from(*value)).collect()
            }
            Self::F64(values) => values.iter().map(|value| Value::from(*value)).collect(),
            Self::I8(values) => values.iter().map(|value| Value::from(*value)).collect(),
            Self::U8(values) => values.iter().map(|value| Value::from(*value)).collect(),
            Self::Bits(bits) => bits
                .bytes()
                .iter()
                .map(|value| Value::from(*value))
                .collect(),
            Self::I64(values) => values.iter().map(|value| Value::from(*value)).collect(),
            Self::U64(values) => values.iter().map(|value| Value::from(*value)).collect(),
            Self::Other(value) => value.clone(),
        }
    }

    /// Reads the JSON form for a field with this kind of number. `None` for null.
    ///
    /// # Errors
    ///
    /// The value is a list with something that does not fit the kind of number.
    pub fn from_json(value: Value, element: &Element) -> Result<Option<Self>> {
        let numbers = match value {
            Value::Null => return Ok(None),
            Value::Array(items) => items,
            other => return Ok(Some(Self::Other(other))),
        };
        let numbers = numbers
            .into_iter()
            .map(|item| match item {
                Value::Number(number) => Ok(number),
                _ => Err(Error::new(
                    ErrorKind::InvalidType,
                    "must contain only numbers",
                )),
            })
            .collect::<Result<Vec<_>>>()?;
        from_numbers(&numbers, element).map(Some)
    }

    /// Changes the numbers to the kind that a field has. It never loses the size of a number: one that does not fit is an error.
    ///
    /// # Errors
    ///
    /// A number does not fit, or one side is bits and the other one is not.
    pub fn into_element(self, element: &Element) -> Result<Self> {
        let fits = match (&self, element) {
            (Self::Other(_), _)
            | (_, Element::Other(_))
            | (Self::F32(_), Element::Float32)
            | (Self::F16(_), Element::Float16)
            | (Self::F64(_), Element::Float64)
            | (Self::I8(_), Element::Int8)
            | (Self::U8(_), Element::Uint8)
            | (Self::Bits(_), Element::Bit)
            | (Self::I64(_), Element::Int64)
            | (Self::U64(_), Element::Uint64) => true,
            (Self::Bits(_), _) | (_, Element::Bit) => {
                return Err(Error::new(
                    ErrorKind::InvalidType,
                    format!("must be a vector of the type '{element}'"),
                ));
            }
            _ => false,
        };
        if fits {
            return Ok(self);
        }
        let Value::Array(items) = self.to_json() else {
            return Ok(self);
        };
        Ok(Self::from_json(Value::Array(items), element)?.unwrap_or(self))
    }

    /// Without knowledge of the field: the smallest type that keeps every number.
    fn guess(value: Value) -> Self {
        let Value::Array(items) = &value else {
            return Self::Other(value);
        };
        if let Some(whole) = items.iter().map(Value::as_i64).collect() {
            return Self::I64(whole);
        }
        if let Some(whole) = items.iter().map(Value::as_u64).collect() {
            return Self::U64(whole);
        }
        let Some(wide) = items.iter().map(Value::as_f64).collect::<Option<Vec<_>>>() else {
            return Self::Other(value);
        };
        let small = wide.iter().map(|value| narrow(*value));
        match small.collect::<Option<Vec<_>>>() {
            Some(small)
                if small
                    .iter()
                    .zip(&wide)
                    .all(|(small, wide)| f64::from(*small).to_bits() == wide.to_bits()) =>
            {
                Self::F32(small)
            }
            _ => Self::F64(wide),
        }
    }
}

/// The biggest 16 bit float.
const LARGEST_F16: f32 = 65504.0;

fn from_numbers(numbers: &[Number], element: &Element) -> Result<Vector> {
    let not_finite = || Error::new(ErrorKind::InvalidValue, "must contain only finite numbers");
    let too_big = || {
        Error::new(
            ErrorKind::InvalidValue,
            format!("must contain only numbers of the type '{element}'"),
        )
    };
    let limits = match element {
        Element::Float64 => {
            let values = numbers.iter().map(Number::as_f64);
            return values
                .collect::<Option<_>>()
                .map(Vector::F64)
                .ok_or_else(not_finite);
        }
        Element::Uint8 | Element::Bit => {
            let values = numbers.iter().map(|value| u8::try_from(whole(value)?).ok());
            let values = values.collect::<Option<_>>().ok_or_else(too_big)?;
            return Ok(match element {
                Element::Bit => Vector::Bits(Bits::from_bytes(values)),
                _ => Vector::U8(values),
            });
        }
        Element::Int8 => {
            let values = numbers.iter().map(|value| i8::try_from(whole(value)?).ok());
            return values
                .collect::<Option<_>>()
                .map(Vector::I8)
                .ok_or_else(too_big);
        }
        Element::Uint64 => {
            let values = numbers
                .iter()
                .map(|value| u64::try_from(whole(value)?).ok());
            return values
                .collect::<Option<_>>()
                .map(Vector::U64)
                .ok_or_else(too_big);
        }
        Element::Int16 => i64::from(i16::MIN)..=i64::from(i16::MAX),
        Element::Int32 => i64::from(i32::MIN)..=i64::from(i32::MAX),
        Element::Int64 => i64::MIN..=i64::MAX,
        Element::Uint16 => 0..=i64::from(u16::MAX),
        Element::Uint32 => 0..=i64::from(u32::MAX),
        Element::Float32 => {
            let values = numbers.iter().map(|value| narrow(value.as_f64()?));
            return values
                .collect::<Option<_>>()
                .map(Vector::F32)
                .ok_or_else(not_finite);
        }
        Element::Float16 => {
            let values = numbers.iter().map(|value| {
                let value = narrow(value.as_f64()?)?;
                (value.abs() <= LARGEST_F16).then_some(value)
            });
            return values
                .collect::<Option<_>>()
                .map(Vector::F16)
                .ok_or_else(too_big);
        }
        Element::Other(_) => {
            let values = numbers.iter().cloned().map(Value::Number).collect();
            return Ok(Vector::guess(Value::Array(values)));
        }
    };
    let values = numbers.iter().map(|value| {
        let value = i64::try_from(whole(value)?).ok()?;
        limits.contains(&value).then_some(value)
    });
    values
        .collect::<Option<_>>()
        .map(Vector::I64)
        .ok_or_else(too_big)
}

/// The number, when it has no part after the point. `1.0` is whole.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the check before it keeps the number inside of the range"
)]
fn whole(number: &Number) -> Option<i128> {
    if let Some(value) = number.as_i64() {
        return Some(value.into());
    }
    if let Some(value) = number.as_u64() {
        return Some(value.into());
    }
    let value = number.as_f64()?;
    (value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_992.0).then_some(value as i128)
}

/// The nearest 32 bit float. `None`: the number is finite and too large.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a vector of 32 bit floats has fewer digits; the size is checked"
)]
fn rounded(value: f64) -> Option<f32> {
    let small = value as f32;
    (small.is_finite() || !value.is_finite()).then_some(small)
}

/// The same, only for a finite number.
fn narrow(value: f64) -> Option<f32> {
    rounded(value).filter(|small| small.is_finite())
}

impl Serialize for Vector {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::F32(values) | Self::F16(values) => values.serialize(serializer),
            Self::F64(values) => values.serialize(serializer),
            Self::I8(values) => values.serialize(serializer),
            Self::U8(values) => values.serialize(serializer),
            Self::Bits(bits) => bits.bytes().serialize(serializer),
            Self::I64(values) => values.serialize(serializer),
            Self::U64(values) => values.serialize(serializer),
            Self::Other(value) => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Vector {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Value::deserialize(deserializer).map(Self::guess)
    }
}

macro_rules! from {
    ($($values:ty => $kind:ident;)*) => {
        $(impl From<$values> for Vector {
            fn from(values: $values) -> Self {
                Self::$kind(values.into())
            }
        })*
    };
}

from! {
    Vec<f32> => F32;
    &[f32] => F32;
    Vec<f64> => F64;
    &[f64] => F64;
    Vec<i8> => I8;
    Vec<u8> => U8;
    Vec<i64> => I64;
    Vec<u64> => U64;
}

impl<const N: usize> From<[f32; N]> for Vector {
    fn from(values: [f32; N]) -> Self {
        Self::F32(values.into())
    }
}

impl<const N: usize> From<[f64; N]> for Vector {
    fn from(values: [f64; N]) -> Self {
        Self::F64(values.into())
    }
}
