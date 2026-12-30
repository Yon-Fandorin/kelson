//! The values that messages are compared with.

use kelson_i18n::Value;

// The integers among the `samples`.
pub const INTEGERS: [i64; 21] = {
    const MAX_EXACT: i64 = (1 << 53) - 1;

    [
        0,
        1,
        2,
        3,
        5,
        11,
        21,
        101,
        1000,
        1001,
        1_234_567,
        1_000_000,
        -1,
        -5,
        -1000,
        -1_234_567,
        MAX_EXACT,
        -MAX_EXACT,
        MAX_EXACT + 1,
        i64::MAX,
        i64::MIN,
    ]
};

// The strings among the `samples` that branches name, or that a number could be taken for.
pub const CHOOSING: [&str; 9] = ["", "0", "1", "5", "one", "other", "few", "male", "female"];

// Values of every kind that a message may get, but those with which the two are meant to differ.
pub fn samples() -> Vec<Value<'static>> {
    let floats = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        0.1,
        0.5,
        1.5,
        2.5,
        -1.5,
        5.5,
        1.02,
        21.1,
        1000.5,
        -1_234_567.25,
        // Above it, the two may choose otherwise, as `differences` shows.
        9_007_199_254_740_991.0,
        1e-7,
    ];
    // These strings exercise display and digit grouping.
    let other_strings = [
        "1000",
        "-1234567",
        "+12345",
        "1234.5",
        "12a45",
        "a\u{0}\u{1}\u{8}b",
        "{ x }",
        "é한글",
        "NaN",
    ];

    INTEGERS
        .into_iter()
        .map(Value::Integer)
        .chain(floats.into_iter().map(Value::Float))
        .chain(
            CHOOSING
                .into_iter()
                .chain(other_strings)
                .map(|text| Value::Text(text.into())),
        )
        .collect()
}
