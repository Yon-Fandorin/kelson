# kelson-i18n

Choose one of the languages an application supports and translate its texts. `texts!` turns
[Fluent](https://projectfluent.org) files into an enum while the crate compiles, so that a missing
translation, name or value is a compile error.

Add this dependency to `Cargo.toml`. You need Rust 1.101 or later.

```toml
[dependencies]
kelson-i18n = "0.1"
```

## Texts

Put the files of each language in `locales/<language>/`. This is `locales/en/app.ftl`:

```ftl
tasks-left = { $count ->
    [one] One task left.
   *[other] { $count } tasks left.
}
greeting = Hello { $name } ({ $id }).
status-paid = Paid
status-shipped = Shipped
```

`locales/ko/app.ftl` translates each of its messages:

```ftl
tasks-left = 할 일이 { $count }개 남았습니다.
greeting = 안녕하세요, { $name }님({ $id }).
status-paid = 결제 완료
status-shipped = 배송 중
```

```rust
mod text {
    // The first language is the default.
    kelson_i18n::texts!("locales", ["en", "ko"]);
}

use kelson_i18n::t;
use text::Text;

fn main() {
    let korean = text::languages().for_tag("ko-KR");

    assert_eq!(korean.text(Text::TasksLeft { count: 3 }), "할 일이 3개 남았습니다.");
    // `t!` converts the values, here a length and a number for a string.
    let items = ["a", "b"];
    assert_eq!(t!(korean, Text::TasksLeft, count = items.len()), "할 일이 2개 남았습니다.");
    assert_eq!(t!(korean, Text::Greeting, name = "Ann", id = 7), "안녕하세요, Ann님(7).");
}
```

- `Text` has one variant for each message outside `errors.ftl`. A value that chooses a branch by
  number or goes to `NUMBER` is an `i64`, and every other value is a `String`.
- The program holds the texts as `texts!` compiled them, with references and terms in place, and no
  Fluent parser. [`Language::text`](https://docs.rs/kelson-i18n/latest/kelson_i18n/struct.Language.html#method.text)
  and `t!` return a `Cow<'static, str>` that can borrow the translation.
- Plural categories, such as `one`, are those of [Unicode CLDR](https://cldr.unicode.org) 48.2. A
  file may use a category only in the languages for which `fluent-bundle` chooses it alike, so that
  tools that use Fluent read the file the same way.
- A message without a translation, a value that the default language does not have, a reference to
  a missing message or term and a syntax error do not compile. The error names the file and line.
- A translation may leave out a variable. With `texts!("locales", ["en", "ko"], same_values)`
  that is a [compile error](https://docs.rs/kelson-i18n/latest/kelson_i18n/macro.texts.html#values-that-a-translation-leaves-out).
- In a private module, rustc can warn about an unused variant unless another message or term
  references it. A library that makes the module public gets no such warning, because its users
  may construct any variant.
- `useGrouping: "true"` writes `1,234,567`, and compiles only for languages that write numbers so.
- A rendered text is not escaped. Escape it before it becomes part of HTML.

Cargo does not notice a new translation file by itself. Add this `build.rs` beside `Cargo.toml`:

```rust
fn main() {
    println!("cargo::rerun-if-changed=locales");
}
```

A screen that styles the values of a text apart from its words takes the text in parts.
`Language::parts` takes a `Text` value, and `t_parts!` takes what `t!` takes. Both return what the
translation writes and each value that it shows. Each translation puts the values in its own order,
so find one by its `name` and not by its place. This makes the number bold:

```rust
mod text {
    kelson_i18n::texts!("locales", ["en", "ko"]);
}

use kelson_i18n::{Part, t_parts};
use text::Text;

fn main() {
    let korean = text::languages().for_tag("ko-KR");

    let mut line = String::new();
    for part in t_parts!(korean, Text::Greeting, name = "Ann", id = 7) {
        match part {
            Part::Literal(text) => line += &text,
            Part::Value { name: "id", text, .. } => line += &format!("**{text}**"),
            Part::Value { text, .. } => line += &text,
        }
    }
    assert_eq!(line, "안녕하세요, Ann님(**7**).");
}
```

A `Text` is not `Copy`. For a key that a screen keeps and shows later, such as the label of a
button, `texts!("locales", ["en", "ko"], fixed)` also makes `Fixed`, a `Copy` value with a
constant for each text of words alone. A message that takes a value has no constant and stays a
`Text`:

```rust
mod text {
    kelson_i18n::texts!("locales", ["en", "ko"], fixed);
}

use text::Fixed;

fn main() {
    let korean = text::languages().for_tag("ko-KR");
    let key = Fixed::StatusPaid;

    let label: &'static str = key.get(korean);
    assert_eq!(label, "결제 완료");
}
```

The `texts` feature, which is on by default, has `texts!`, `t!` and `t_parts!`. Without default
features the crate chooses a language and has `Catalog`. The `axum` feature makes `Language` and
`RequestLanguage` arguments of axum handlers for the requests that `kelson-http` serves.
It also lets you choose a language from a request's headers with `Languages::for_headers`. The
[`kelson-http` README](https://github.com/Yon-Fandorin/kelson/blob/main/crates/http/README.md)
shows how to serve routes with `Http`.

## Translations of errors

`errors.ftl` in a language folder holds the translations of the error codes of `kelson-error`,
with `.help` for the help of an error. Its messages may be missing in every language, without a
compile error, and make no variant of `Text`. This is `locales/ko/errors.ftl`:

```ftl
order-not_found = 주문 { $id }을 찾을 수 없습니다.
    .help = 주문 번호를 확인해 주세요.
```

Give the module to the renderer with `Renderer::new().with_catalog(text::all())`, or to
`Http::texts` of `kelson-http`. `texts!` checks
these files as it checks the others, and `kelson_error::assert_catalog!` checks their keys and
variables against the codes of the program in a test, which can also require the translations. See
[Translate an error](https://github.com/Yon-Fandorin/kelson/blob/main/crates/error/README.md#translate-an-error).

Translations from elsewhere implement `Catalog`, which looks up a message by its key in one
language.

## Choosing a language

`Languages` takes the list once, with the default first, and chooses from it for an
`Accept-Language` header, a saved tag or a terminal. `text::languages()` is the list of a
`texts!` module.

`Languages` and the `Language`s it gives are `Copy`, so a closure or the state of a screen takes
them as they are. Each different list stays in memory until the program ends.

```rust
use kelson_i18n::Languages;

fn main() -> Result<(), kelson_i18n::InvalidLanguage> {
    // The first language is the default.
    let languages = Languages::new(["en", "ko"])?;

    // The `Accept-Language` header of a request.
    assert_eq!(languages.for_header("ko-KR, en;q=0.8").as_str(), "ko");
    // A choice that a user saved. An unsupported tag gives the default.
    assert_eq!(languages.for_tag("ko").as_str(), "ko");
    assert_eq!(languages.for_tag("fr").as_str(), "en");
    // Preferences in order, such as the `navigator.languages` of a browser.
    assert_eq!(languages.for_tags(["fr", "ko-KR", "en"]).as_str(), "ko");

    // The language of the user's terminal.
    println!("{}", languages.for_terminal());

    Ok(())
}
```

Use `find` when the absence of a supported language needs its own path, such as reporting a
language that a user typed on the command line.

## How a language is chosen

For one requested tag, `find` takes the first of these that is supported.

1. The tag itself.
2. A more specific language (`pt` can give `pt-BR`).
3. A parent (`ko-KR` gives `ko`).
4. Another region or variant of the language (`pt-PT` can give `pt-BR`).

When several languages fit one step, the one with more subtags comes first, then one that names
its writing system, and then the order of your list. In step 4, a language that names no other
region comes before all of these.

A Chinese region implies a writing system, so `zh-TW`, `zh-HK` and `zh-MO` never match `zh-Hans`,
and `zh-CN` and `zh-SG` never match `zh-Hant`. When the request names or implies a writing system, a
language that names none, such as `zh`, comes after those in that system, so `zh-HK` takes `zh-TW`
before `zh`. A POSIX locale can name one as well, with
`@cyrillic`, `@devanagari` or `@latin`: `sr_RS@latin` gives `sr-Latn` and not `sr-Cyrl`.
Extensions such as `-u-ca-gregory` are left out of a requested tag.

Language codes are compared as they are written, so `nb-NO` does not match `no`, nor `iw` `he`.
List the current code, such as `nb`, `he`, `id` or `fil`.

## Headers

An `Accept-Language` header lists ranges, such as `fr-CA` or `*`, each with a weight. `for_header`
follows the weights. When several ranges cover a supported language, the most specific one sets its
weight, so `fr, fr-CA;q=0.1` ranks `fr-CA` low.

- A browser may send `zh-TW,zh;q=0.9`. A range without a writing system keeps the one of a
  higher range of the same language, so `zh` asks for `zh-Hant` here. If only `zh-Hans` is
  supported, `zh` takes it, because the header does name `zh`.
- A `q=0` language is not chosen while another one is left. `zh-Hant;q=0` also refuses `zh-TW`,
  `zh-HK` and `zh-MO`, except a region that the header asks for.
- `*` means that any language will do, so the header's other ranges take a parent but no other
  region. With `en` and `pt-BR` listed, `pt-PT` gives `pt-BR`, and `pt-PT,*;q=0.1` gives `en`.

## In a terminal

`for_terminal` reads the first of `LC_ALL`, `LC_MESSAGES` and `LANG` that is not empty. As in GNU
gettext, the `LANGUAGE` list comes before that locale and ends at a `C` in it. The `C` and `POSIX` locales give the
default language. When all three variables are empty or unset, Windows is asked for the user's
preferred languages; other systems give the default. `LANGUAGE` alone is not read.

## Documentation

- [API documentation](https://docs.rs/kelson-i18n)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
