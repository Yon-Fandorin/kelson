use std::fmt;

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{MapAccess, Visitor},
};
use serde_json::Value;

use super::{Error, display::cause_message};
use crate::{Args, Kind};

/// A serializable record of an error. See [`Error::to_record`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ErrorRecord {
    /// Error code, such as `order.not_found`.
    pub code: String,
    /// Error kind. A name from a newer version reads as [`Kind::Internal`].
    #[serde(deserialize_with = "read_kind")]
    pub kind: Kind,
    /// The HTTP status clients see.
    pub status: u16,
    /// The public message, if any.
    pub public_message: Option<String>,
    /// Context, outermost first.
    pub contexts: Vec<String>,
    /// The underlying error and its sources, outermost first.
    pub causes: Vec<String>,
    /// Arguments, including those an internal error keeps for logs.
    #[serde(deserialize_with = "read_args")]
    pub args: Args,
}

impl Error {
    /// Builds a serializable record of the whole error, including context and the full source
    /// chain, for dead-letter records and operator tools. Never send it to clients. Keep
    /// sensitive values out of context strings and custom error messages, which are copied
    /// verbatim.
    #[must_use]
    pub fn to_record(&self) -> ErrorRecord {
        ErrorRecord {
            code: self.code().as_str().to_owned(),
            kind: self.kind(),
            status: self.status(),
            public_message: self.public_message().map(str::to_owned),
            contexts: self.contexts().iter().rev().cloned().collect(),
            causes: self.source_chain().map(cause_message).collect(),
            args: self.args().clone(),
        }
    }
}

fn read_kind<'de, D: Deserializer<'de>>(input: D) -> Result<Kind, D::Error> {
    if !input.is_human_readable() {
        return Kind::deserialize(input);
    }

    let name = String::deserialize(input)?;

    Ok(Kind::ALL
        .iter()
        .copied()
        .find(|kind| kind.as_str() == name)
        .unwrap_or(Kind::Internal))
}

// Reads arguments in wire order so that round trips preserve their insertion order.
fn read_args<'de, D: Deserializer<'de>>(input: D) -> Result<Args, D::Error> {
    struct Arguments;

    impl<'de> Visitor<'de> for Arguments {
        type Value = Args;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a map of error arguments")
        }

        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Args, M::Error> {
            let mut args = Args::new();
            while let Some((name, value)) = map.next_entry::<String, Value>()? {
                args.insert(name, &value);
            }

            Ok(args)
        }
    }

    input.deserialize_map(Arguments)
}
