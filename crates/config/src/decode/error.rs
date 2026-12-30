use figment::error::{Actual, Kind};
use kelson_secret::__private::EMPTY;

use super::deserializer::ENUM_TAG;
use crate::{Diagnostic, source::Snapshot, units};

pub fn decoding_failure(snapshot: &Snapshot, error: figment::Error) -> Diagnostic {
    let reason = match &error.kind {
        Kind::InvalidType(..) => "wrong type",
        Kind::InvalidValue(Actual::Other(input), expected) if input == units::QUANTITY => {
            match expected.as_str() {
                units::DURATION_FORMAT => {
                    "invalid duration; expected digits followed by ns, us, ms, s, m, h or d"
                },
                units::DURATION_RANGE => "duration out of range",
                units::SIZE_FORMAT => {
                    "invalid byte size; expected digits followed by B, KiB, MiB, GiB or TiB"
                },
                units::SIZE_RANGE => "byte size out of range",
                _ => "invalid value",
            }
        },
        Kind::InvalidValue(_, expected) if expected == EMPTY => "empty secret",
        Kind::InvalidLength(_, expected) if expected == ENUM_TAG => "expected one enum variant",
        Kind::InvalidLength(..) => "wrong length",
        Kind::UnknownVariant(..) => "unknown variant",
        Kind::UnknownField(..) => "unknown key",
        Kind::MissingField(field) => return snapshot.missing_key(&error.path, field),
        Kind::DuplicateField(_) => "duplicate key",
        _ => "invalid value",
    };

    snapshot.diagnose(&error.path, reason)
}
