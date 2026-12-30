//! The macro that generates a module of texts.

/// Generates the `Text` enum from the `.ftl` files of a directory, with one variant for each
/// message outside `errors.ftl`.
///
/// Put it in its own module, with the directory relative to `Cargo.toml` and the supported
/// languages. **The first language is the default.** The files of a language are
/// `<directory>/<language>/*.ftl`.
///
/// ```
/// mod text {
///     kelson_i18n::texts!("locales", ["en", "ko"]);
/// }
/// use text::Text;
///
/// let korean = text::languages().for_tag("ko-KR");
/// assert_eq!(korean.text(Text::TasksLeft { count: 3 }), "할 일이 3개 남았습니다.");
/// ```
///
/// With `locales/en/app.ftl` holding:
///
/// ```ftl
/// tasks-left = { $count ->
///     [one] One task left.
///    *[other] { $count } tasks left.
/// }
/// ```
///
/// The module then has:
///
/// - `pub enum Text`, which is `Clone`, `Debug`, `PartialEq` and `Eq`, with a variant for each
///   message outside `errors.ftl`. A key such as `tasks-left` is the variant `TasksLeft`, and a
///   variable such as `$user-name` is the field `user_name`. A value that chooses a branch by
///   number or goes to `NUMBER` is an `i64`, and every other value is a `String`. The documentation
///   of a variant shows its translations.
/// - `pub fn languages()`, the [`Languages`](crate::Languages) of the list.
/// - `pub fn all()`, the [`Texts<Module>`](crate::Texts) behind them.
/// - `pub enum Module {}`, which has no values and tells the `Texts` of this module from those of
///   others.
/// - with `fixed`, `pub struct Fixed`, which has a constant for each text of words alone; see
///   [Fixed texts](#fixed-texts).
///
/// Render a `Text` with [`Language::text`](crate::Language::text), and use [`t!`](crate::t) to
/// convert values on the way. [`Language::parts`](crate::Language::parts) and
/// [`t_parts!`](crate::t_parts) give the same text in parts, with each value apart from the words.
///
/// While the crate compiles, `texts!` puts references and terms in place and decides the selects on
/// what the files write. The program holds one string for the texts of each language, one for each
/// value and attribute in its `errors.ftl`, and no Fluent parser or resolver.
///
/// # Partial languages
///
/// Every listed language, also a regional one such as `en-GB`, translates every message. A
/// language listed in `partial` may leave messages out; its parents and then the default language
/// stand in for them. What a message refers to is looked up in the language of the message.
///
/// ```
/// mod text {
///     kelson_i18n::texts!("tests/partial", ["en", "ko"], partial = ["en-GB"]);
/// }
/// use text::Text;
///
/// let british = text::languages().for_tag("en-GB");
/// assert_eq!(british.text(Text::Color), "Colour");
/// assert_eq!(british.text(Text::Size), "Size");
/// ```
///
/// # Values that a translation leaves out
///
/// With `same_values`, each translation must use every variable of the default message. Without
/// it, translations may leave variables out. The check covers only translated messages in a
/// partial language and skips `errors.ftl`.
///
/// Showing a variable, choosing a branch by it or passing it to a term counts as use, including
/// through references. For example, `{ -t(x: NUMBER($id)) }` uses `$id` even if `-t = T` never
/// reads `$x`. The check does not guarantee that the value appears in the output.
///
/// No option excuses a single message. A translation that does not need a value in one message can
/// still choose by it, with `*[other]` as the only branch.
///
/// `partial`, `same_values` and `fixed` may come in any order.
///
/// ```
/// mod text {
///     kelson_i18n::texts!("locales", ["en", "ko"], same_values);
/// }
/// ```
///
/// # Fixed texts
///
/// A `Text` is not `Copy`, since a variant may hold values, and renders as a `Cow`. With `fixed`,
/// the module also has `Fixed` for a key that a screen keeps and shows later, such as the label of
/// a button: it is `Copy`, and `Fixed::get` lends its text as `&'static str`, choosing the language
/// as [`Language::text`](crate::Language::text) does.
///
/// ```
/// mod text {
///     kelson_i18n::texts!("locales", ["en", "ko"], fixed);
/// }
/// use text::Fixed;
///
/// let korean = text::languages().for_tag("ko-KR");
/// let key = Fixed::StatusPaid;
/// let label = move || key.get(korean);
/// assert_eq!(label(), "결제 완료");
/// ```
///
/// `Fixed` has a constant for each message whose translations are all words as they stand, also
/// through references and terms. A message has none if it takes a value, or if its translation in
/// any language holds a control character below U+0009, such as `{ "\u0001" }`; render those as a
/// `Text`. The messages of `errors.ftl` have none either. Where all you need is to render one key
/// again and again, `language.text(&key)` does that with a `Text` too.
///
/// # Plural categories
///
/// `texts!` chooses a plural category, such as `[one]`, with the rules of CLDR 48.2. The rules of
/// `fluent-bundle` differ from them in some languages, and a file may use a category only where
/// both choose alike, so that it reads the same to tools that use Fluent:
///
/// | Language | Refused categories |
/// |---|---|
/// | `ar`, `ars`, `be` | `[few]`, `[many]` |
/// | `br`, `mo`, `ro` | `[few]` |
/// | `ca`, `es`, `fr`, `he`, `it`, `iw`, `pt`, `scn` | `[many]` |
/// | `kw` | `[two]` |
/// | `lt` | `[one]`, `[few]` |
/// | `lv`, `prg` | `[zero]` |
/// | `mt` | `[two]`, `[few]`, `[many]` |
///
/// A script or region follows its language. A language that was not compared, such as `cv` or a
/// variant of `pt-PT`, may not use any category. A language without `zero` in CLDR may not use
/// `[zero]`; write `[0]`. Where a language is in the table or was not compared, `[other]` must be
/// the default and the last branch, `*[other]`. Number branches, such as `[1]`, work in every
/// language. Put them before all plural categories, even those that would never match the number.
/// Beside number branches alone, a default with a name of its own, such as `*[more]`, stands for
/// the numbers that are not listed.
///
/// # What fails to compile
///
/// - A message that a complete language does not translate, or that the default language does not
///   have.
/// - A variable that the default language does not have, and with `same_values`, a variable of the
///   default language that a translation leaves out.
/// - A reference to a message or term that the language does not define, and a reference cycle.
/// - A key that a language defines twice, also in two files, and two keys with one variant name,
///   such as `cart-count` and `cart_count`.
/// - A variable that chooses a branch by name in one place and is a number in another.
/// - A key or variable that cannot be a name in Rust, such as `$self`.
/// - A message with attributes, a function other than `NUMBER`, and a `NUMBER` option other than
///   `useGrouping`.
/// - `useGrouping: "true"`, which writes `1,234,567`, in a language that kelson has not checked to
///   write numbers so, or in a value that a term call passes.
/// - A plural category that the language may not use, one beside a name, such as `[one]` beside
///   `[admin]`, or one in another case, such as `[One]`, unless a branch beside it has a name that
///   spells no category.
/// - A number branch that is written as no value is, such as `[1.0]`, or that is on a term
///   attribute, which is text, and a number beyond ±(2⁵³−1).
/// - A key that a select lists twice, and a number branch after a plural category, such as `[0]`
///   after `[one]`, which may take its number first.
/// - A braced or quoted value inside `NUMBER` where a number chooses the branch.
/// - A term call with an argument without a name, a term that shows a variable it is not passed, a
///   term with arguments that calls another term, and a choice by a missing argument after a term
///   calls another.
/// - A value that a term call passes and no branch of the term matches, unless `*[other]` takes any
///   text, or a name that the term does not read while it chooses by one that the call leaves out.
/// - A text of more than 100 placeables, or one that grows past 64 KiB once its references and
///   terms are in place, counting every branch that stays.
/// - A syntax error, a missing folder, a folder that is not in the list, and a `.ftl` file that is
///   not read: one outside a language folder, in a folder below one, or with an extension such as
///   `.FTL`.
///
/// # Error translations
///
/// `errors.ftl` holds the translations of error codes, such as `order-not_found` for
/// `order.not_found`, with `.help` for the help of an error. They may be missing in every language,
/// without a compile error, and make no variant of `Text`. `all()` implements
/// [`Catalog`](crate::Catalog) with them and nothing else, so
/// `kelson_error::Renderer::with_catalog` takes it:
///
/// ```ignore
/// let renderer = Renderer::new().with_catalog(text::all());
/// ```
///
/// `kelson_error::assert_catalog!(text::all())` checks their keys and variables against the codes
/// of the program in a test, and with `complete` requires the translations of the languages that
/// are not partial, except an English default language, whose text `#[error]` gives. What it
/// checks them by, such as the `file:line` of each message, is left out of a program that does not
/// call it.
///
/// Their messages are checked as texts are, with these differences: a key may have the attribute
/// `.help`, which one `kelson-kind-` or `kelson-status-` cannot, and a number branch may have a
/// decimal point, such as `[1.5]`, since an argument of an error may have a fraction. A digit that
/// is not zero must end it. In `be`, `br`, `he`, `is`, `iw`, `kw`, `lt`, `lv` and `prg`, such a
/// branch is an error: Fluent's plural rules for them do not treat a fraction as CLDR does, so a
/// fraction is text there, which takes no plural category.
///
/// kelson's own messages, such as `kelson-kind-not_found`, are not in your files, so a file cannot
/// refer to them. Define a term and refer to that instead.
///
/// # Unused texts
///
/// In a private module, rustc can warn about an unused variant unless another message or term
/// references it. A library that makes the module public gets no such warning, because its users
/// may construct any variant. Here `tests/unused` has the messages `used`, `referenced`, which
/// `used` refers to, and `unused`, which shows a value:
///
/// ```
/// #![deny(dead_code)]
/// mod text {
///     kelson_i18n::texts!("tests/unused", ["en", "ko"]);
/// }
/// use text::Text;
///
/// fn main() {
///     let english = text::languages().default_language();
///     english.text(Text::Used);
///     kelson_i18n::t!(english, Text::Unused, name = "Ann");
/// }
/// ```
///
/// Without `Text::Unused` it does not compile:
///
/// ```compile_fail
/// #![deny(dead_code)]
/// mod text {
///     kelson_i18n::texts!("tests/unused", ["en", "ko"]);
/// }
/// use text::Text;
///
/// fn main() {
///     let english = text::languages().default_language();
///     english.text(Text::Used);
/// }
/// ```
///
/// With `fixed`, a use of `Fixed::Used` is a use of `Text::Used`, and a text that neither names is
/// reported once, as its variant:
///
/// ```
/// #![deny(dead_code)]
/// mod text {
///     kelson_i18n::texts!("tests/unused", ["en", "ko"], fixed);
/// }
/// use text::{Fixed, Text};
///
/// fn main() {
///     let english = text::languages().default_language();
///     Fixed::Used.get(english);
///     kelson_i18n::t!(english, Text::Unused, name = "Ann");
/// }
/// ```
///
/// Without `Fixed::Used` it does not compile:
///
/// ```compile_fail
/// #![deny(dead_code)]
/// mod text {
///     kelson_i18n::texts!("tests/unused", ["en", "ko"], fixed);
/// }
/// use text::Text;
///
/// fn main() {
///     let english = text::languages().default_language();
///     kelson_i18n::t!(english, Text::Unused, name = "Ann");
/// }
/// ```
///
/// # Lints
///
/// The generated code allows lints that would point at names and code that you cannot edit:
/// `dead_code`, `unused_variables`, `unused_qualifications`, `unreachable_pub`,
/// `missing_copy_implementations`, `non_camel_case_types`, `non_snake_case`,
/// `clippy::exhaustive_enums` and the Clippy groups `all`, `pedantic` and `nursery`. A crate that
/// forbids one of the single lints cannot use `texts!`, though one that denies it can. A forbidden
/// group, such as `unused`, `warnings` or `clippy::pedantic`, gets a warning that a future version
/// of Rust will reject.
///
/// # When files change
///
/// Cargo rebuilds the crate when a file that was read changes or disappears, but it does not
/// notice a new file until the crate is rebuilt for another reason. A `build.rs` beside
/// `Cargo.toml` whose `main` runs `println!("cargo::rerun-if-changed=locales");` closes that gap.
///
/// A library keeps its own texts in its own directory. Include the directory in the package if
/// `Cargo.toml` lists `include`.
///
/// # HTML
///
/// A rendered text is not escaped, and neither are the values in it. Escape it before it becomes
/// part of HTML, as the template engines do for a string.
#[macro_export]
macro_rules! texts {
    ($($input:tt)*) => {
        $crate::__texts!($crate; $($input)*);
    };
}
