//! Accepts a text or a variant path and field values for `t!` and `t_parts!`.

/// Renders a text in a language, converting each value into its field.
///
/// The language comes first, then a `Text` variant and its values by field name. `name` alone
/// stands for `name = name`.
///
/// ```
/// mod text {
///     kelson_i18n::texts!("locales", ["en", "ko"]);
/// }
/// use kelson_i18n::t;
/// use text::Text;
///
/// let english = text::languages().default_language();
/// let items = ["a", "b"];
/// let name = String::from("Ann");
///
/// assert_eq!(t!(english, Text::TasksLeft, count = items.len()), "2 tasks left.");
/// assert_eq!(t!(english, Text::Greeting, name, id = 7_u32), "Hello Ann (7).");
/// ```
///
/// A field that is a number takes any integer. One that is a string also takes `&str`, `String`,
/// `&String` and `Cow<str>`. An integer that does not fit `i64` is written digit for digit.
///
/// [`t_parts!`](crate::t_parts) takes the same and returns the text in parts.
///
/// A text that is already a value goes in as it is, and `t!` does not move it:
///
/// ```
/// # mod text { kelson_i18n::texts!("locales", ["en", "ko"]); }
/// # use kelson_i18n::t;
/// # use text::Text;
/// struct Notice {
///     title: Text,
/// }
///
/// let english = text::languages().default_language();
/// let notice = Notice {
///     title: Text::StatusPaid,
/// };
///
/// assert_eq!(t!(english, notice.title), "Paid");
/// assert_eq!(t!(english, Text::StatusShipped), "Shipped");
/// ```
///
/// A wrong name, a missing value and a value of the wrong kind do not compile:
///
/// ```compile_fail
/// # mod text { kelson_i18n::texts!("locales", ["en", "ko"]); }
/// # use kelson_i18n::t;
/// # use text::Text;
/// # let english = text::languages().default_language();
/// t!(english, Text::TasksLeft, count = "3");
/// ```
///
/// ```compile_fail
/// # mod text { kelson_i18n::texts!("locales", ["en", "ko"]); }
/// # use kelson_i18n::t;
/// # use text::Text;
/// # let english = text::languages().default_language();
/// t!(english, Text::Greeting, name = "Ann");
/// ```
///
/// ```compile_fail
/// # mod text { kelson_i18n::texts!("locales", ["en", "ko"]); }
/// # use kelson_i18n::t;
/// # use text::Text;
/// # let english = text::languages().default_language();
/// t!(english, Text::TaskLeft, count = 3);
/// ```
///
/// ```compile_fail
/// # mod text { kelson_i18n::texts!("locales", ["en", "ko"]); }
/// # use kelson_i18n::t;
/// # use text::Text;
/// # let english = text::languages().default_language();
/// t!(english, Text::Greeting, name = 1.5, id = 7);
/// ```
#[macro_export]
macro_rules! t {
    // The `@render` arms take the arguments of `t!` and `t_parts!`. The first group names the
    // `Language` method for an existing text and the function that renders a text built here.
    //
    // This arm takes a variable or constant that holds a text.
    (@render [$method:ident $localize:ident] $language:expr, $text:ident $(,)?) => {
        $language.$method(&$text)
    };

    (@render $render:tt $language:expr, $($text:ident)::+, $($values:tt)+) => {
        $crate::t!(@values $render [$language] [$($text)::+] [] [$($values)+] [$($values)+])
    };

    // A path from `::` needs arms of its own, since a repetition cannot carry it along.
    (@render $render:tt $language:expr, ::$($text:ident)::+, $($values:tt)+) => {
        $crate::t!(@values $render [$language] [::$($text)::+] [] [$($values)+] [$($values)+])
    };

    // These arms take a variant without values. A variant with values reports them as missing.
    (@render [$method:ident $localize:ident] $language:expr, $($text:ident)::+ $(,)?) => {
        $language.$method($($text)::+ {})
    };

    (@render [$method:ident $localize:ident] $language:expr, ::$($text:ident)::+ $(,)?) => {
        $language.$method(::$($text)::+ {})
    };

    // These arms take a path that ends in `::`. It does not compile, but an editor completes the
    // name after it only if the path stays a path here.
    (@render [$method:ident $localize:ident] $language:expr, $($text:ident ::)+) => {
        $language.$method($($text ::)+)
    };

    (@render [$method:ident $localize:ident] $language:expr, ::$($text:ident ::)+) => {
        $language.$method(::$($text ::)+)
    };

    // This arm takes any other expression.
    (@render [$method:ident $localize:ident] $language:expr, $($text:tt)*) => {
        $language.$method(&$($text)*)
    };

    // These arms take the values one by one. The second list repeats the first so that a value
    // written as a name alone keeps its place in errors.
    (@values $render:tt $language:tt $text:tt [$($done:tt)*]
        [$field:ident = $value:expr $(, $($rest:tt)*)?] [$_whole:expr $(, $($again:tt)*)?]
    ) => {
        $crate::t!(@values $render $language $text [$($done)* ($field = $value)]
            [$($($rest)*)?] [$($($again)*)?])
    };

    (@values $render:tt $language:tt $text:tt [$($done:tt)*]
        [$field:ident $(, $($rest:tt)*)?] [$value:expr $(, $($again:tt)*)?]
    ) => {
        $crate::t!(@values $render $language $text [$($done)* ($field = $value)]
            [$($($rest)*)?] [$($($again)*)?])
    };

    (@values [$method:ident $localize:ident] [$language:expr] [$($path:tt)+]
        [$(($field:ident = $value:expr))+] [] []
    ) => {{
        let mut overflow = $crate::__private::Overflow::default();
        let text = $($path)+ {
            $($field: $crate::__private::field($value, ::core::stringify!($field), &mut overflow)),+
        };

        $crate::__private::$localize(&$language, &text, &overflow)
    }};

    ($language:expr, $($text:tt)*) => {
        $crate::t!(@render [text localize] $language, $($text)*)
    };
}

/// Renders a text in parts, as [`Language::parts`](crate::Language::parts) does, converting each
/// value into its field as [`t!`](crate::t) does.
///
/// It takes what [`t!`](crate::t) takes and returns the [`Part`](crate::Part)s of the text, so a
/// screen can style the values apart from the words. Each translation puts the values in its own
/// order, so find one by its `name` and not by its place among the parts.
///
/// ```
/// mod text {
///     kelson_i18n::texts!("locales", ["en", "ko"]);
/// }
/// use kelson_i18n::{Part, t_parts};
/// use text::Text;
///
/// let english = text::languages().default_language();
/// let items = ["a", "b"];
///
/// let mut line = String::new();
/// for part in t_parts!(english, Text::TasksLeft, count = items.len()) {
///     match part {
///         Part::Literal(text) => line += &text,
///         Part::Value { name: "count", text, .. } => line += &format!("**{text}**"),
///         Part::Value { text, .. } => line += &text,
///     }
/// }
/// assert_eq!(line, "**2** tasks left.");
/// ```
#[macro_export]
macro_rules! t_parts {
    ($language:expr, $($text:tt)*) => {
        $crate::t!(@render [parts localize_parts] $language, $($text)*)
    };
}
