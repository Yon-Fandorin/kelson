//! Checks how derived errors format field names, positions and paths.

use std::path::PathBuf;

use kelson_error::Error;

#[test]
fn tuple_placeholders_select_fields_by_position() {
    #[derive(Debug, Error)]
    enum MoveError {
        #[error(Internal, "moved {1} from {0}")]
        Moved(String, String),
    }

    let error = MoveError::Moved("a".into(), "b".into());
    assert_eq!(error.to_string(), "moved b from a");
}

#[test]
fn derive_displays_decomposed_field_names() {
    #[derive(Debug, Error)]
    #[error(
        Internal,
        "{e\u{301}}/{x\u{301}}/{\u{1100}\u{1161}}",
        code = "derive.decomposed_field_names"
    )]
    struct DecomposedNamesError {
        é: u32,
        x́: u32,
        가: u32,
    }

    let error = DecomposedNamesError {
        é: 11,
        x́: 22,
        가: 33,
    };
    assert_eq!(error.to_string(), "11/22/33");
}

#[test]
fn path_formatting_keeps_pointer_and_debug_output_in_logs() {
    #[derive(Debug, Error)]
    enum FileError {
        #[error(
            NotFound,
            "missing {path} at {path:p} ({path:?})",
            message = "missing file"
        )]
        Missing { path: PathBuf },
    }

    let error = Error::from(FileError::Missing {
        path: "orders".into(),
    });
    let log = error.to_string();
    assert!(log.starts_with("missing orders at 0x"), "{log}");
    assert!(log.ends_with(r#"("orders")"#), "{log}");
    assert_eq!(error.public_message(), Some("missing file"));
    // The public message omits the field, which stays a translation argument.
    assert_eq!(error.arg_value::<String>("path").as_deref(), Some("orders"));
}

#[test]
fn display_uses_the_field_type_even_for_aliases_and_unrelated_paths() {
    use std::{fmt, path::Path as StdPath};

    use kelson_error::serde::Serialize;

    type FileName = PathBuf;

    #[derive(Debug, Serialize)]
    #[serde(crate = "kelson_error::serde")]
    struct Path;

    impl fmt::Display for Path {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.pad("user")
        }
    }

    impl Path {
        fn display(&self) -> &'static str {
            "unrelated"
        }

        fn __kelson_display(&self) -> &'static str {
            "private"
        }
    }

    #[derive(Debug, Serialize)]
    #[serde(crate = "kelson_error::serde")]
    struct Borrowed;

    impl Borrowed {
        fn __kelson_display(self: &&Self) -> &'static str {
            "private"
        }
    }

    impl fmt::Display for &Borrowed {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("borrowed")
        }
    }

    #[derive(Debug, Error)]
    enum LocationError {
        #[error(NotFound, "{name} {custom:>6} {path} {note}")]
        Missing {
            name: FileName,
            custom: Path,
            note: Borrowed,
            path: &'static StdPath,
        },
    }

    assert_eq!(Path.display(), "unrelated");
    assert_eq!(Path.__kelson_display(), "private");
    assert_eq!((&Borrowed).__kelson_display(), "private");

    let error = Error::from(LocationError::Missing {
        name: "orders".into(),
        custom: Path,
        note: Borrowed,
        path: StdPath::new("archive"),
    });
    assert_eq!(error.to_string(), "orders   user archive borrowed");
    assert_eq!(
        error.public_message(),
        Some("orders   user archive borrowed")
    );
}
