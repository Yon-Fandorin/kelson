use figment::value::{Dict, Value};
use kelson_secret::__private::NEWTYPE;
use serde::de::{
    Deserializer, Error, IntoDeserializer, Unexpected, Visitor, value::MapAccessDeserializer,
};

use super::access::{Fields, Trace};

// `decoding_failure` recognizes the error for a table that does not name one variant by this text.
pub const ENUM_TAG: &str = "one enum variant";

pub struct Decoder<'a, 's> {
    value: &'a Value,
    trace: &'a mut Trace<'s>,
}

impl<'a, 's> Decoder<'a, 's> {
    pub fn new(value: &'a Value, trace: &'a mut Trace<'s>) -> Self {
        Self { value, trace }
    }
}

// The target of a request is known here, so the text of a whole reference or of a variable is read
// for it. Text that does not parse stays a string, which the visitor rejects as the wrong type.
impl<'s> Decoder<'_, 's> {
    fn flag<'de, V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, figment::Error> {
        match self.unparsed().and_then(|text| text.parse().ok()) {
            Some(flag) => visitor.visit_bool(flag),
            None => self.deserialize_any(visitor),
        }
    }

    fn integer<'de, V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, figment::Error> {
        let Some(number) = self.unparsed().and_then(|text| text.parse::<i128>().ok()) else {
            return self.deserialize_any(visitor);
        };

        // Validator records a rejected integer as JSON, which holds only this range.
        if let Ok(number) = i64::try_from(number) {
            visitor.visit_i64(number)
        } else if let Ok(number) = u64::try_from(number) {
            visitor.visit_u64(number)
        } else {
            Err(Error::invalid_value(Unexpected::Other("integer"), &visitor))
        }
    }

    fn float<'de, V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, figment::Error> {
        // `f64` parsing turns digits that overflow into an infinity, which TOML rejects.
        let number = self.trace.written().and_then(|text| {
            let number = text.parse::<f64>().ok()?;
            let overflowed = number.is_infinite() && text.contains(|c: char| c.is_ascii_digit());

            (!overflowed).then_some(number)
        });

        match number {
            Some(number) => visitor.visit_f64(number),
            None => self.deserialize_any(visitor),
        }
    }

    // A variable that looks like a number or boolean is text here too, such as `0012`.
    fn string<'de, V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, figment::Error> {
        match self.trace.written() {
            Some(text) => visitor.visit_str(text),
            None => self.deserialize_any(visitor),
        }
    }

    // Integer and boolean fields can use the value already parsed from a variable.
    fn unparsed(&self) -> Option<&'s str> {
        self.trace
            .written()
            .filter(|_| matches!(self.value, Value::String(..)))
    }
}

// Each invocation routes the requests for one kind of target to the method that reads it.
macro_rules! deserialize_typed {
    ($read:ident: $($method:ident)*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
            self.$read(visitor)
        }
    )*};
}

impl<'de> Deserializer<'de> for Decoder<'_, '_> {
    type Error = figment::Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Dict(_, fields) => self.trace.visit_map(fields, visitor),
            Value::Array(_, items) => self.trace.visit_seq(items, visitor),
            scalar => scalar.deserialize_any(visitor),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.value {
            Value::Empty(..) => self.value.deserialize_option(visitor),
            _ => visitor.visit_some(self),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        // `SecretString` reads with `deserialize_any`, so this name is how it asks for a string.
        if name == NEWTYPE {
            return self.string(visitor);
        }

        visitor.visit_newtype_struct(self)
    }

    // A positional array cannot supply named fields for later validation diagnostics.
    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.deserialize_map(visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        if matches!(self.value, Value::Array(..)) {
            return Err(Self::Error::invalid_type(Unexpected::Seq, &"a table"));
        }

        // A section whose keys are all commented out is empty in YAML, and a table in TOML.
        if matches!(self.value, Value::Empty(..)) {
            return visitor.visit_map(&mut Fields::new(&Dict::new(), self.trace));
        }

        self.deserialize_any(visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        let Value::Dict(_, fields) = self.value else {
            // The name of a unit variant is a string.
            return match self.trace.written() {
                Some(text) => visitor.visit_enum(text.into_deserializer()),
                None => self.value.deserialize_enum(name, variants, visitor),
            };
        };

        if fields.len() != 1 {
            return Err(Self::Error::invalid_length(fields.len(), &ENUM_TAG));
        }

        visitor.visit_enum(MapAccessDeserializer::new(Fields::new(fields, self.trace)))
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        self.trace.ignore();

        visitor.visit_unit()
    }

    deserialize_typed!(flag: deserialize_bool);
    deserialize_typed!(integer:
        deserialize_i8 deserialize_i16 deserialize_i32 deserialize_i64 deserialize_i128
        deserialize_u8 deserialize_u16 deserialize_u32 deserialize_u64 deserialize_u128
    );
    deserialize_typed!(float: deserialize_f32 deserialize_f64);
    deserialize_typed!(string:
        deserialize_char deserialize_str deserialize_string deserialize_bytes deserialize_byte_buf
        deserialize_identifier
    );

    serde::forward_to_deserialize_any! {
        unit unit_struct seq tuple tuple_struct
    }
}
