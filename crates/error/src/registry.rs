//! The registry of error types: how `?` finds the [`CodedError`] implementation behind a plain
//! `std::error::Error`, and how tools list every code.

use std::{
    any::{TypeId, type_name},
    collections::{HashMap, HashSet},
    error::Error as StdError,
    sync::OnceLock,
};

use crate::{CodeInfo, CodedError, builtin};

// The owner that `code_owners` lists for kelson's built-in codes.
pub const BUILTIN_OWNER: &str = "kelson";

// A registered error type. `#[derive(Error)]` and `#[register_error]` submit one per type.
#[derive(Debug)]
#[doc(hidden)]
pub struct Registration {
    type_id: TypeId,
    type_name: fn() -> &'static str,
    cast: Caster,
    codes: fn() -> &'static [CodeInfo],
}

type BoxedError = Box<dyn StdError + Send + Sync + 'static>;

type Caster = fn(BoxedError) -> Result<Box<dyn CodedError>, BoxedError>;

impl Registration {
    // Returns the registration for the type `T`.
    #[must_use]
    pub const fn of<T: CodedError>() -> Self {
        Self {
            type_id: TypeId::of::<T>(),
            type_name: type_name::<T>,
            cast: |error| {
                error
                    .downcast::<T>()
                    .map(|error| error as Box<dyn CodedError>)
            },
            codes: T::codes,
        }
    }
}

inventory::collect!(Registration);

// Converts a boxed error into its registered `CodedError`, reusing the source allocation on
// success and returning the original error on a miss. A boxed trait object has no concrete
// type id at the call site, so without `type_id` each registered type is tried in turn.
pub fn into_coded_error(
    type_id: Option<TypeId>,
    mut error: BoxedError,
) -> Result<Box<dyn CodedError>, BoxedError> {
    static CASTERS: OnceLock<HashMap<TypeId, Caster>> = OnceLock::new();
    let casters = CASTERS.get_or_init(|| {
        registrations()
            .map(|entry| (entry.type_id, entry.cast))
            .collect()
    });

    if let Some(id) = type_id {
        return match casters.get(&id) {
            Some(cast) => cast(error),
            None => Err(error),
        };
    }

    for cast in casters.values() {
        match cast(error) {
            Ok(coded) => return Ok(coded),
            Err(source) => error = source,
        }
    }

    Err(error)
}

/// Returns every registered code, including kelson's own, once per defining type.
#[must_use]
pub fn registered_codes() -> Vec<CodeInfo> {
    code_owners().map(|(_, info)| info).collect()
}

// Returns every registered code with the name of the type that defines it (`kelson` for kelson's
// own), once per type.
pub fn code_owners() -> impl Iterator<Item = (&'static str, CodeInfo)> {
    let builtins = builtin::CODES.iter().map(|info| (BUILTIN_OWNER, *info));
    let mut seen = HashSet::new();
    let application = registrations()
        .filter(move |entry| seen.insert(entry.type_id))
        .flat_map(|entry| {
            let owner = (entry.type_name)();

            (entry.codes)().iter().map(move |info| (owner, *info))
        });

    builtins.chain(application)
}

fn registrations() -> impl Iterator<Item = &'static Registration> {
    inventory::iter::<Registration>.into_iter()
}
