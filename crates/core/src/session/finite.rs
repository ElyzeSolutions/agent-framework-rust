//! Refuses numbers that JSON cannot hold.
//!
//! `serde_json` writes `null` for NaN and infinity, without an error. A saved session would lose the value and nobody would see it.

use std::fmt::{Display, Write};

use serde::ser::{
    Error as _, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant,
    SerializeTuple, SerializeTupleStruct, SerializeTupleVariant, Serializer,
};
use serde_json::{Error, Result, Value};

/// The JSON of a value. `key` is its place in the state, for the text of an error.
pub(super) fn to_json<T: Serialize + ?Sized>(key: &str, value: &T) -> Result<Value> {
    checked(format!("Session state value at state.{key}"), value)
}

/// The JSON of a value, when JSON can hold all of its numbers.
///
/// # Errors
/// The value has no JSON form, or it has a number that is not finite. `serde_json` alone writes `null` for such a number.
pub fn finite_json<T: Serialize + ?Sized>(value: &T) -> Result<Value> {
    checked("The number at $".to_owned(), value)
}

fn checked<T: Serialize + ?Sized>(mut place: String, value: &T) -> Result<Value> {
    value.serialize(Check(&mut place))?;
    serde_json::to_value(value)
}

/// Looks at each number and writes nothing.
struct Check<'a>(&'a mut String);

/// Looks at the items of a list, a map or a struct.
struct Items<'a> {
    place: &'a mut String,
    /// The length of the place without an item.
    start: usize,
    index: usize,
}

impl Items<'_> {
    fn check<T: Serialize + ?Sized>(&mut self, name: impl Display, value: &T) -> Result<()> {
        // Writing to a text never fails.
        let _ = write!(self.place, "{name}");
        value.serialize(Check(self.place))?;
        self.place.truncate(self.start);
        Ok(())
    }

    fn check_next<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        let index = self.index;
        self.index += 1;
        self.check(format_args!("[{index}]"), value)
    }
}

impl<'a> Check<'a> {
    fn items(self) -> Items<'a> {
        Items {
            start: self.0.len(),
            place: self.0,
            index: 0,
        }
    }
}

macro_rules! harmless {
    ($($method:ident($($value:ty),*);)*) => {
        $(fn $method(self, $(_: $value),*) -> Result<()> {
            Ok(())
        })*
    };
}

impl<'a> Serializer for Check<'a> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Items<'a>;
    type SerializeTuple = Items<'a>;
    type SerializeTupleStruct = Items<'a>;
    type SerializeTupleVariant = Items<'a>;
    type SerializeMap = Items<'a>;
    type SerializeStruct = Items<'a>;
    type SerializeStructVariant = Items<'a>;

    harmless! {
        serialize_bool(bool);
        serialize_i8(i8);
        serialize_i16(i16);
        serialize_i32(i32);
        serialize_i64(i64);
        serialize_i128(i128);
        serialize_u8(u8);
        serialize_u16(u16);
        serialize_u32(u32);
        serialize_u64(u64);
        serialize_u128(u128);
        serialize_char(char);
        serialize_str(&str);
        serialize_bytes(&[u8]);
        serialize_none();
        serialize_unit();
        serialize_unit_struct(&'static str);
        serialize_unit_variant(&'static str, u32, &'static str);
    }

    fn serialize_f32(self, value: f32) -> Result<()> {
        self.serialize_f64(value.into())
    }

    fn serialize_f64(self, value: f64) -> Result<()> {
        if value.is_finite() {
            return Ok(());
        }
        let text = format!("{} must be a finite float.", self.0);
        Err(Error::custom(text))
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<()> {
        value.serialize(self)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<()> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<()> {
        self.items().check(format_args!(".{variant}"), value)
    }

    fn serialize_seq(self, _: Option<usize>) -> Result<Items<'a>> {
        Ok(self.items())
    }

    fn serialize_tuple(self, _: usize) -> Result<Items<'a>> {
        Ok(self.items())
    }

    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Items<'a>> {
        Ok(self.items())
    }

    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Items<'a>> {
        Ok(self.items())
    }

    fn serialize_map(self, _: Option<usize>) -> Result<Items<'a>> {
        Ok(self.items())
    }

    fn serialize_struct(self, _: &'static str, _: usize) -> Result<Items<'a>> {
        Ok(self.items())
    }

    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Items<'a>> {
        Ok(self.items())
    }
}

macro_rules! list {
    ($($contract:ident::$method:ident)*) => {
        $(impl $contract for Items<'_> {
            type Ok = ();
            type Error = Error;

            fn $method<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
                self.check_next(value)
            }

            fn end(self) -> Result<()> {
                Ok(())
            }
        })*
    };
}

list! {
    SerializeSeq::serialize_element
    SerializeTuple::serialize_element
    SerializeTupleStruct::serialize_field
    SerializeTupleVariant::serialize_field
}

macro_rules! fields {
    ($($contract:ident)*) => {
        $(impl $contract for Items<'_> {
            type Ok = ();
            type Error = Error;

            fn serialize_field<T: Serialize + ?Sized>(
                &mut self,
                name: &'static str,
                value: &T,
            ) -> Result<()> {
                self.check(format_args!(".{name}"), value)
            }

            fn end(self) -> Result<()> {
                Ok(())
            }
        })*
    };
}

fields!(SerializeStruct SerializeStructVariant);

impl SerializeMap for Items<'_> {
    type Ok = ();
    type Error = Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<()> {
        // The key goes to the place now, and `check` removes it after the value.
        match serde_json::to_value(key)? {
            Value::String(key) => self.place.extend([".", &key]),
            other => self.place.extend([".", &other.to_string()]),
        }
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<()> {
        self.check("", value)
    }

    fn end(self) -> Result<()> {
        Ok(())
    }
}
