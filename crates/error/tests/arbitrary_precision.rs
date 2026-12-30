//! With `serde_json/arbitrary_precision`, an argument can be an integer that neither `i64` nor
//! `u64` holds, and a translation shows every digit of it. Run with
//! `cargo test -p kelson-error --features serde_json/arbitrary_precision --test
//! arbitrary_precision`.

use kelson_error::{Error, Kind, RenderContext, Renderer};
use kelson_i18n::Languages;

mod text {
    kelson_i18n::texts!("tests/locales", ["en", "ko"]);
}

#[test]
fn an_integer_beyond_64_bits_keeps_every_digit() {
    let english = Languages::new(["en"]).unwrap().default_language();
    let context = RenderContext::new().with_language(english);
    let renderer = Renderer::new().with_catalog(text::all());
    let order = || Error::new(Kind::InvalidArgument, "order.id").arg("port", 8080);

    for (error, id) in [
        (
            order().arg("id", u128::MAX),
            "340282366920938463463374607431768211455",
        ),
        (
            order().arg("id", i128::from(i64::MIN) - 5),
            "-9223372036854775813",
        ),
    ] {
        let rendered = renderer.render(&error, &context);

        assert_eq!(rendered.detail, format!("ID {id} on port 8080"));
        assert_eq!(rendered.args.get("id").unwrap().to_string(), id);
    }
}
