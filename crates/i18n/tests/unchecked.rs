//! A program that does not check its translations leaves out what they are checked by, such as
//! the paths of their files, though it takes all of them.

#![cfg(feature = "texts")]

use std::{env, error::Error, fs, hint::black_box};

use kelson_i18n::Catalog;

mod text {
    kelson_i18n::texts!("tests/locales", ["en", "ko"]);
}

#[test]
fn a_program_that_does_not_check_its_translations_holds_no_path_of_their_files()
-> Result<(), Box<dyn Error>> {
    // An error renderer takes the catalog as a trait object.
    let catalog: &dyn Catalog = black_box(text::all());
    let korean = text::languages().for_tag("ko");
    let message = catalog
        .message(korean, "order-not_found", None, &[])
        .ok_or("no translation")?;

    let program = fs::read(env::current_exe()?)?;
    let holds = |sought: &str| {
        program
            .windows(sought.len())
            .any(|window| window == sought.as_bytes())
    };

    // The message shows that the search finds what the program holds.
    assert!(holds(&message));
    // Writing the extension backwards keeps the test itself from embedding it.
    let extension: String = "ltf.".chars().rev().collect();
    assert!(!holds(&extension));

    Ok(())
}
