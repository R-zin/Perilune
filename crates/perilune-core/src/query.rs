//! A small serde deserializer for flat `application/x-www-form-urlencoded` text.

use core::fmt;

use serde::de::{self, DeserializeOwned, DeserializeSeed, IntoDeserializer, MapAccess, Visitor};
use serde::forward_to_deserialize_any;

use crate::extract::percent_decode;

#[derive(Debug)]
pub(crate) struct Error;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid query")
    }
}
impl core::error::Error for Error {}
impl de::Error for Error {
    fn custom<T: fmt::Display>(_: T) -> Self {
        Error
    }
}

pub(crate) fn from_str<T: DeserializeOwned>(query: &str, scratch: &mut [u8]) -> Result<T, Error> {
    T::deserialize(Pairs { rest: query, value: "", scratch })
}

struct Pairs<'q, 's> {
    rest: &'q str,
    value: &'q str,
    scratch: &'s mut [u8],
}

impl<'de> de::Deserializer<'de> for Pairs<'_, '_> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_map(self)
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 u8 u16 u32 u64 f32 f64 char str string bytes byte_buf option unit
        unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier ignored_any
    }
}

impl<'de> MapAccess<'de> for Pairs<'_, '_> {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Error> {
        loop {
            if self.rest.is_empty() {
                return Ok(None);
            }
            let (pair, rest) = self.rest.split_once('&').unwrap_or((self.rest, ""));
            self.rest = rest;
            if !pair.is_empty() {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                self.value = value;
                let key = percent_decode(key, true, self.scratch).ok_or(Error)?;
                return seed.deserialize(Value(key)).map(Some);
            }
        }
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Error> {
        let value = percent_decode(self.value, true, self.scratch).ok_or(Error)?;
        seed.deserialize(Value(value))
    }
}

struct Value<'a>(&'a str);

macro_rules! numbers {
    ($($method:ident $visit:ident,)*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
            visitor.$visit(self.0.parse().map_err(|_| Error)?)
        }
    )*};
}

impl<'de> de::Deserializer<'de> for Value<'_> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_str(self.0)
    }

    numbers! {
        deserialize_i8 visit_i8, deserialize_i16 visit_i16,
        deserialize_i32 visit_i32, deserialize_i64 visit_i64,
        deserialize_u8 visit_u8, deserialize_u16 visit_u16,
        deserialize_u32 visit_u32, deserialize_u64 visit_u64,
        deserialize_f32 visit_f32, deserialize_f64 visit_f64,
        deserialize_char visit_char,
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.0 {
            "true" | "1" | "on" => visitor.visit_bool(true),
            "false" | "0" | "off" => visitor.visit_bool(false),
            _ => Err(Error),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        if self.0.is_empty() { visitor.visit_none() } else { visitor.visit_some(self) }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_enum(self.0.into_deserializer())
    }

    forward_to_deserialize_any! {
        str string bytes byte_buf unit unit_struct seq tuple tuple_struct map struct identifier
        ignored_any
    }
}

#[cfg(test)]
mod tests {
    use super::from_str;
    use serde::Deserialize;

    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(rename_all = "lowercase")]
    enum Unit {
        Celsius,
        Kelvin,
    }

    #[derive(Debug, Deserialize, PartialEq)]
    struct Q {
        n: u8,
        name: Option<heapless::String<8>>,
        #[serde(default)]
        on: bool,
        unit: Option<Unit>,
    }

    fn parse(q: &str) -> Result<Q, super::Error> {
        from_str(q, &mut [0; 16])
    }

    #[test]
    fn reads_flat_structs() {
        let q = parse("n=7&name=a+%26b&&on=1&extra=x&unit=kelvin").unwrap();
        assert_eq!(q.n, 7);
        assert_eq!(q.name.as_deref(), Some("a &b"));
        assert!(q.on);
        assert_eq!(q.unit, Some(Unit::Kelvin));
        assert_eq!(parse("n=1&name=").unwrap().name, None);
    }

    #[test]
    fn refuses_bad_input() {
        for q in [
            "",
            "n=256",
            "n=-1",
            "n=1&n=2",
            "n=1&on=yes",
            "n=%zz",
            "n=1&unit=rankine",
            "n=1&name=123456789",
        ] {
            assert!(parse(q).is_err(), "{q}");
        }
    }
}
