use std::{collections::HashMap, iter::Enumerate, slice};

use figment::{
    error::Kind,
    value::{Dict, Value, dict},
};
use serde::de::{
    DeserializeOwned, DeserializeSeed, Error, IntoDeserializer, MapAccess, SeqAccess, Visitor,
};

use super::deserializer::Decoder;

pub fn value<T: DeserializeOwned>(
    value: &Value,
    path: &[String],
    texts: &HashMap<Vec<String>, String>,
) -> Result<(T, Vec<Vec<String>>), figment::Error> {
    // `path` is where `value` is. The paths in `texts`, of an error and of an ignored key all start
    // at the top of the settings.
    let mut trace = Trace {
        texts,
        keys: path.to_vec(),
        ignored: Vec::new(),
    };

    let decoded = T::deserialize(Decoder::new(value, &mut trace)).map_err(|mut error| {
        error.path.splice(0..0, path.iter().cloned());

        error
    })?;

    Ok((decoded, trace.ignored))
}

pub struct Trace<'s> {
    texts: &'s HashMap<Vec<String>, String>,
    keys: Vec<String>,
    ignored: Vec<Vec<String>>,
}

impl<'s> Trace<'s> {
    // Returns the text from a single reference or an unquoted variable at the current key.
    pub fn written(&self) -> Option<&'s str> {
        self.texts.get(&self.keys).map(String::as_str)
    }

    pub fn ignore(&mut self) {
        self.ignored.push(self.keys.clone());
    }

    pub fn visit_map<'de, V: Visitor<'de>>(
        &mut self,
        fields: &Dict,
        visitor: V,
    ) -> Result<V::Value, figment::Error> {
        let mut access = Fields::new(fields, self);
        let result = visitor.visit_map(&mut access).map_err(|mut error| {
            // Serde rejects a duplicate alias before reading its value.
            if matches!(error.kind, Kind::DuplicateField(_))
                && error.path.is_empty()
                && let Some((key, _)) = access.pending
            {
                error.path.push(key.clone());
            }

            error
        })?;

        if access.pending.is_some() || access.entries.len() != 0 {
            return Err(Error::invalid_length(fields.len(), &"fewer fields"));
        }

        Ok(result)
    }

    pub fn visit_seq<'de, V: Visitor<'de>>(
        &mut self,
        items: &[Value],
        visitor: V,
    ) -> Result<V::Value, figment::Error> {
        let mut access = Items {
            entries: items.iter().enumerate(),
            trace: self,
        };

        let result = visitor.visit_seq(&mut access)?;
        if access.entries.len() != 0 {
            return Err(Error::invalid_length(items.len(), &"fewer elements"));
        }

        Ok(result)
    }

    fn decode_child<'de, S: DeserializeSeed<'de>>(
        &mut self,
        key: String,
        value: &Value,
        seed: S,
    ) -> Result<S::Value, figment::Error> {
        self.keys.push(key);
        let mut result = seed.deserialize(Decoder::new(value, self));

        // A deserializer may recover. Restore the parent even on failure and
        // keep the child's key on the error that belongs to it.
        let key = self.keys.pop();
        if let (Some(key), Err(error)) = (key, &mut result) {
            error.path.insert(0, key);
        }

        result
    }
}

pub struct Fields<'a, 's> {
    entries: dict::Iter<'a>,
    pending: Option<(&'a String, &'a Value)>,
    trace: &'a mut Trace<'s>,
}

impl<'a, 's> Fields<'a, 's> {
    pub fn new(fields: &'a Dict, trace: &'a mut Trace<'s>) -> Self {
        Self {
            entries: fields.iter(),
            pending: None,
            trace,
        }
    }
}

impl<'de> MapAccess<'de> for Fields<'_, '_> {
    type Error = figment::Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        if self.pending.is_some() {
            return Err(Self::Error::custom("unread value"));
        }

        self.pending = self.entries.next();
        let Some((key, _)) = self.pending else {
            return Ok(None);
        };

        seed.deserialize(key.as_str().into_deserializer())
            .map(Some)
            .map_err(|mut error: figment::Error| {
                error.path.insert(0, key.clone());

                error
            })
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        let (key, value) = self
            .pending
            .take()
            .ok_or_else(|| Self::Error::custom("missing value"))?;

        self.trace.decode_child(key.clone(), value, seed)
    }
}

struct Items<'a, 's> {
    entries: Enumerate<slice::Iter<'a, Value>>,
    trace: &'a mut Trace<'s>,
}

impl<'de> SeqAccess<'de> for Items<'_, '_> {
    type Error = figment::Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        let Some((index, value)) = self.entries.next() else {
            return Ok(None);
        };

        self.trace
            .decode_child(index.to_string(), value, seed)
            .map(Some)
    }
}
