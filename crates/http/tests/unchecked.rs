//! A server that does not check its translations leaves out what they are checked by, such as the
//! paths of their files, though `Http::texts` takes them.

#![cfg(test)]

use std::{env, error::Error, fs, hint::black_box};

use axum::Router;
use kelson_http::{Http, lifecycle::Lifecycle};
use kelson_i18n::Catalog;

mod text {
    kelson_i18n::texts!("tests/locales", ["en", "ko"]);
}

#[test]
fn a_server_that_does_not_check_its_translations_holds_no_path_of_their_files()
-> Result<(), Box<dyn Error>> {
    let lifecycle = Lifecycle::new();
    let router = Http::new(Router::new())
        .texts(text::all())
        .into_router(lifecycle.handle());
    black_box(&router);
    let korean = text::languages().for_tag("ko");
    let message = text::all()
        .message(korean, "store-busy", None, &[])
        .ok_or("no translation")?;

    let program = fs::read(env::current_exe()?)?;
    let holds = |sought: &str| {
        program
            .windows(sought.len())
            .any(|window| window == sought.as_bytes())
    };

    // The message shows that the search finds what the program holds.
    assert!(holds(&message));
    // Reversed here, or the program would hold it for this test.
    let extension: String = "ltf.".chars().rev().collect();
    assert!(!holds(&extension));

    Ok(())
}
