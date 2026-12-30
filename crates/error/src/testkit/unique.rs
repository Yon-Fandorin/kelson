//! Checks that no two error types define the same code.

use std::collections::HashMap;

use crate::registry::{BUILTIN_OWNER, code_owners};

/// Generates a test that fails when two error types define the same code. The test checks built-in
/// codes and codes from registered error types linked into the test binary. The check excludes
/// codes from unregistered manual implementations, even when their errors are converted with
/// [`Error::from_coded`](crate::Error::from_coded). The derive already rejects duplicates within
/// one enum at compile time.
///
/// Put the check in the crate that defines your errors, for example in `src/lib.rs` or
/// `src/main.rs`. Enable the `testkit` feature on the `kelson-error` dev-dependency.
///
/// ```
/// #[cfg(test)]
/// kelson_error::assert_unique_codes!();
/// ```
///
/// An integration test in `tests/codes.rs` is a separate binary. Link each library that
/// defines errors with `use my_app as _;` before the macro call. The check fails if it finds
/// only built-in codes. It cannot detect a missing library when other libraries are linked.
#[macro_export]
macro_rules! assert_unique_codes {
    () => {
        #[test]
        fn kelson_unique_codes() {
            $crate::testkit::assert_unique_codes();
        }
    };
}

/// Panics unless every registered code belongs to one error type. See [`assert_unique_codes!`].
///
/// # Panics
///
/// Panics if no application codes are linked or if any code appears more than once.
pub fn assert_unique_codes() {
    let mut problems = Vec::new();
    let mut codes: HashMap<&str, &str> = HashMap::new();
    let mut has_application_codes = false;

    // `code_owners` lists each registered type once, so any repeated row is a collision, even
    // between two types whose names read the same.
    for (owner, info) in code_owners() {
        has_application_codes |= owner != BUILTIN_OWNER;
        if let Some(first) = codes.insert(info.code, owner) {
            problems.push(format!(
                "code `{}` is defined twice: by `{first}` and by `{owner}`",
                info.code
            ));
        }
    }

    assert!(
        has_application_codes,
        "no application error codes found. Put assert_unique_codes!() in the crate defining \
         the errors or link that crate in the test with `use my_app as _;`"
    );
    problems.sort();
    assert!(
        problems.is_empty(),
        "duplicate codes:\n- {}",
        problems.join("\n- ")
    );
}
