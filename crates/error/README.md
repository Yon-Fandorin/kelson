# kelson-error

Errors with stable codes, translated messages and HTTP Problem Details.
For JSON-RPC responses, pass your renderer to `kelson_jsonrpc::JsonRpcError::render`.

Add this dependency to `Cargo.toml`. You need Rust 1.101 or later.

```toml
[dependencies]
kelson-error = "0.1"
```

Give a failure a stable code once. Use `?` to keep that code as it crosses into
`kelson_error::Result`. The examples below use independent snippets. Only
`derive` is enabled by default.

| Feature | What it adds |
| --- | --- |
| `derive` | `#[derive(Error)]` and `#[register_error]` |
| `axum` | HTTP error responses and the `Path`, `Query`, and `Json` extractors |
| `utoipa` | `ToSchema` for `Problem` and its fields with utoipa 6 |
| `sqlx` | Error kinds for sqlx 0.9 errors |
| `validator` | Field violations from validator 0.21 |
| `testkit` | Checks for codes, translations, and, with `axum`, HTTP responses |

## Reject a cancellation

An order can be missing or already shipped. Give each case its own code and let
the caller distinguish them. Here the API uses HTTP 409 for a shipped order.

```rust
use kelson_error::{Error, Result, ensure};

#[derive(Debug, Error)]
enum OrderError {
    #[error(NotFound, "order {id} not found")]
    NotFound { id: u64 },

    #[error(FailedPrecondition, "order {id} already shipped", status = 409)]
    AlreadyShipped { id: u64 },
}

struct Order { shipped: bool }

fn check_cancel(id: u64, order: Option<&Order>) -> Result<()> {
    let order = order.ok_or(OrderError::NotFound { id })?;
    ensure!(!order.shipped, OrderError::AlreadyShipped { id });

    Ok(())
}

assert_eq!(check_cancel(99, None).unwrap_err().code(), OrderError::NOT_FOUND);
let shipped = Order { shipped: true };
assert_eq!(check_cancel(42, Some(&shipped)).unwrap_err().status(), 409);
```

The string in `#[error(..)]`, with the field values in it, is the `detail` that
clients read, unless the kind is `Internal`. Keep secrets out of it, or give
clients other text with `message = ".."`, which leaves the string to the logs.
`help = ".."` adds a suggested fix, which responses can send. Named fields of a
public error also become its arguments, which translations read and responses can
send, even when no text shows them. The derive excludes sources, backtraces and
fields marked with `skip`, `retry_after` or `violations`. Public text cannot show
a field marked with `#[error(skip)]`.

## Convert internal errors

Derive `kelson_error::Error` for errors that clients or other programs see. For
errors that stay inside your app, use `thiserror` or a plain enum. Do not put both
derives on one type, because both read `#[error]`.

Turn an internal error into a public one with `From`. `#[from]` gives a whole type
one code, and a hand-written `From` can pick a code for each case. A plain enum
that does not implement `std::error::Error` needs the hand-written one.

A function that returns `Result<_, OrderError>` converts with `?` alone. In one that
returns `kelson_error::Result`, write `.map_err(OrderError::from)?`. A `?` without it
turns a `thiserror` error into `kelson.internal`, and only the logs get the details.
This example also uses `thiserror` 2.

```rust
use kelson_error::{Error, Result};

#[derive(Debug, thiserror::Error)]
enum StoreError {
    #[error("no row for order {0}")]
    Missing(u64),
    #[error("cannot read the order file")]
    Read(#[source] std::io::Error),
}

#[derive(Debug, thiserror::Error)]
#[error("payment gateway timed out")]
struct GatewayError;

#[derive(Debug, Error)]
enum OrderError {
    #[error(NotFound, "order {id} not found")]
    NotFound { id: u64 },

    #[error(Unavailable, "order storage is not available")]
    Storage(#[source] StoreError),

    #[error(Unavailable, "payment is not available")]
    Payment(#[from] GatewayError),
}

impl From<StoreError> for OrderError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Missing(id) => Self::NotFound { id },
            error => Self::Storage(error),
        }
    }
}

fn load(id: u64) -> Result<(), StoreError> {
    Err(StoreError::Missing(id))
}

fn cancel(id: u64) -> Result<()> {
    load(id).map_err(OrderError::from)?;

    Ok(())
}

fn unconverted(id: u64) -> Result<()> {
    load(id)?;

    Ok(())
}

assert_eq!(cancel(7).unwrap_err().code(), OrderError::NOT_FOUND);
assert_eq!(unconverted(7).unwrap_err().code(), "kelson.internal");
let payment = kelson_error::Error::from(OrderError::from(GatewayError));
assert_eq!(payment.code(), OrderError::PAYMENT);
```

## Choose a code style

Set the style once in the `Cargo.toml` of the package defining the errors:

```toml
[package.metadata.kelson.errors]
code-style = "SCREAMING_SNAKE_CASE"
```

`OrderError::AlreadyShipped` then produces `ORDER_ALREADY_SHIPPED`. Without this
setting it remains `order.already_shipped`. Prefix a style with `dot.` to keep a
dot between the type and variant. The crate documentation lists all supported
styles. An explicit `#[error(..., code = "PAY-0042")]` keeps that exact code.
Published codes are contracts; pin them before changing a style.

## Translate an error

Add `kelson-i18n` to your dependencies and give the renderer the language of a
request, one of your application's `Languages`. kelson's own errors, common
messages and HTTP titles have English and Korean messages without further setup.

```rust
use kelson_error::{Error, Kind, RenderContext, Renderer};
use kelson_i18n::Languages;

let languages = Languages::new(["en", "ko"])?;
let context = RenderContext::new().with_language(languages.for_header("ko-KR"));
let error = Error::new(Kind::NotFound, "order.not_found");
let problem = Renderer::new().problem(&error, &context);
assert_eq!(problem.detail, "요청한 리소스를 찾을 수 없습니다.");

Ok::<(), kelson_i18n::InvalidLanguage>(())
```

Write your own messages in the `errors.ftl` of each language of a `texts!`
module of `kelson-i18n`, such as `locales/ko/errors.ftl`. The default language
needs its folder and a file too, which can stay empty, since `#[error]` already
has its text. A key is the error
code with dots replaced by `-` and literal hyphens by `--`, and `.help` is the
help of the error. For a code beginning with a digit, prepend `code---`. The
valid error code `NUMBER` maps to `NUMBER`, which names a function in these
files. Choose a different code if you need a translation.

This translates `OrderError::NotFound` of
[the first example](#reject-a-cancellation), whose field `id` is the argument:

```ftl
order-not_found = 주문 { $id }을 찾을 수 없습니다.
    .help = 주문 번호를 확인해 주세요.
```

Give the module to the renderer or to `Http::texts` of `kelson-http`. Enable
`testkit` on the `kelson-error` dev-dependency and put `assert_catalog!` at
module scope so `cargo test` finds the test it generates.

```rust,ignore
use kelson_error::Renderer;

mod text {
    kelson_i18n::texts!("locales", ["en", "ko"]);
}

fn renderer() -> Renderer {
    Renderer::new().with_catalog(text::all())
}

#[cfg(test)]
kelson_error::assert_catalog!(text::all());
```

Add the [`build.rs` for `texts!`](https://docs.rs/kelson-i18n/latest/kelson_i18n/macro.texts.html#when-files-change)
so Cargo notices new translation files.

`texts!` checks syntax, terms, numbers and plural categories at build time.
`assert_catalog!` fails for unknown keys, variables that are not public
arguments and error keys outside `errors.ftl`. Run `cargo test -- --show-output`
to see coverage for each language, including the built-in codes. For codes
created with `Error::new` or validator rules, pass a list of `CodeInfo` values
as the second argument.

Missing messages are allowed, so a Korean page can show the English of
`#[error]`. To fail the test for missing messages, replace the invocation
above with this one. If you pass a list of codes, put `complete` after it.

```rust,ignore
#[cfg(test)]
kelson_error::assert_catalog!(text::all(), complete);
```

Each language then needs a message for every public code in its own
`errors.ftl`, except for the codes of kelson in English and Korean, which
kelson translates. The failure names the file and the keys that it lacks. A
language listed in `partial` needs none, and neither does an English default
language, since the message of `#[error]` is taken to be its text. With a
default in another language, both it and English need every message. `.help`
may be missing, and the messages of kinds and HTTP statuses are not asked for.

The codes are those of every crate linked into the test, and one `texts!`
module has to translate them all. Leave `complete` out if your translations are
spread over several modules.

The renderer tries the requested language and its parents (such as `pt` for
`pt-BR`), then the default language and its parents, skipping duplicates. In each, your
message comes before kelson's. A message that shows an argument that the error
lacks is passed over. Without a translation, a public error shows its public
message and help. The public message and help of kelson's own codes are its
English for them, so they stand in place of the built-in English messages.

Rewording one of kelson's messages suppresses its built-in help in that
language. If you omit `.help`, the renderer tries the next language. In
English it first checks for help on the error itself, even when you replace
the message.

A built-in message that uses the wording of a kind, such as `kelson.timeout`,
follows your `kelson-kind-*` message. A file cannot refer to kelson's
messages otherwise.

Translations from elsewhere, such as a database that changes while the program
runs, implement `kelson_i18n::Catalog`.

Without a language, including in axum's default error response, the renderer
translates nothing. Render explicitly with a request context for localized HTTP
responses, and if your axum app chooses the language from `Accept-Language`,
append `Vary: Accept-Language` to the response. `kelson-http` chooses it for
every request from the languages of `Http::texts` or `Http::languages`, and
sets this header and `Cache-Control: no-store` on error responses.

Numbers have no digit separators by default. Use
`{ NUMBER($count, useGrouping: "true") }` for comma grouping, in the languages
that write numbers so. Selectors still match the ungrouped number. The only
supported option is `useGrouping`, with the string `"true"` or `"false"` (the
default).

`Args` stores each value as the JSON it serializes to: a `bool` stays a boolean, a `Vec`
becomes an array and `None` becomes `null`. Use `renderer.include([ResponseField::Args])` to send
them in the top-level `args` field. A client that restores the error with
`kelson_jsonrpc::RemoteError::restore` can then declare the same field types as yours.
A value nested more than 64 arrays and objects deep is stored as its JSON text.

Translations show booleans as `true` or `false` and arrays and objects as compact JSON. A `null`
argument counts as missing, so the message falls back. The `Texts` of `texts!` shows integers
outside ±(2⁵³ − 1) as text, which keeps every digit. Responses keep them as numbers.

By default, `serde_json` cannot store integers below `i64::MIN` or above
`u64::MAX` in a JSON value. `Args` omits values that fail to serialize.
To keep larger IDs, pass them as strings or enable `arbitrary_precision` on
`serde_json` in your app.

## Reject bad input before the handler runs

Enable `axum` on `kelson-error`. The example also uses `serde` 1 with its `derive`
feature. Import the extractors from `kelson_error` and keep the usual axum handler
signature. Put `Json` last because it reads the body.

```rust
use kelson_error::{Json, Path, Query, Result};
use kelson_error::axum::{Router, routing::post};
use kelson_error::serde_json::{Value, json};
use serde::Deserialize;

#[derive(Deserialize)]
struct Options { preview: bool }

#[derive(Deserialize)]
struct Update { qty: u32 }

async fn preview(
    Path(id): Path<u64>,
    Query(options): Query<Options>,
    Json(update): Json<Update>,
) -> Result<Json<Value>> {
    Ok(Json(json!({ "id": id, "qty": update.qty, "preview": options.preview })))
}

let app: Router = Router::new().route("/orders/{id}", post(preview));
```

Send `POST /orders/42?preview=true` with `Content-Type: application/json` and
`{"qty":3}` to get `{"id":42,"qty":3,"preview":true}`. Change one input to see the failure.

| Input | HTTP | Code |
| --- | --- | --- |
| `/orders/abc` or `?preview=maybe` | 400 | `kelson.invalid_request` |
| Incomplete JSON | 400 | `kelson.invalid_request` |
| Missing or unsupported JSON content type | 415 | `kelson.invalid_request` |
| `{"qty":"three"}` | 422 | `kelson.invalid_request` |
| Body over axum's extraction limit | 413 | `kelson.payload_too_large` |

The default body for the invalid order ID is
`{"code":"kelson.invalid_request","detail":"The path parameters are not valid."}`.
These extractors also use the renderer of the request's context, such as that of
`Http::renderer`, or else one installed with `init_http_renderer`.
Existing axum extractors and middleware keep their own responses.

For `{"qty":"three"}`, the default 422 response includes the first field error.

```json
{
  "code": "kelson.invalid_request",
  "detail": "The JSON body does not match the expected format.",
  "errors": [{"pointer": "/qty", "code": "validation.type"}]
}
```

`Json` keeps the rejected value and Serde's message private. The JSON Pointer
uses keys from the request, so treat map keys as untrusted input. A long key
can make the response larger. The `validation.type` field code works without
`validator`.

A missing field points to its containing object. When Serde buffers input,
as with `#[serde(flatten)]` or internally tagged enums, the pointer can also
refer to the enclosing object. The empty pointer `""` means the whole body.
If the path is unknown, `Json` omits `errors`.

Return `Json(value)` directly to get HTTP 500 with `kelson.internal` if serialization
fails. The serializer's error message stays private. In a tuple such as
`(StatusCode::CREATED, Json(value))`, axum applies 201 even if serialization fails.

## Validate a quantity after parsing

Enable `validator` on `kelson-error` and add `validator` 0.21 with its `derive`
feature. A quantity of zero parses as a number but fails the range check.

```rust
use kelson_error::{Result, builtin};
use validator::Validate;

#[derive(Validate)]
struct CreateOrder {
    #[validate(range(min = 1, max = 99))]
    qty: u32,
}

fn check(input: &CreateOrder) -> Result<()> {
    input.validate()?;

    Ok(())
}

let error = check(&CreateOrder { qty: 0 }).unwrap_err();
assert_eq!(error.code(), builtin::VALIDATION_FAILED);
assert_eq!(error.violations().unwrap().iter().next().unwrap().pointer, "/qty");
```

HTTP and JSON-RPC include rule parameters such as `min` and `max` in
`errors[].args` by default. Keep secrets out of custom parameters and messages.

Validating a list directly gives paths such as `/0/qty`. Validator reports
positions for maps and sets too. Avoid the field name `_tmp_validator`.
Validator uses it for lists, and a nested field with that name can hide
errors in sibling fields even when the field is a scalar. Build `Violations`
directly if you need that name or the actual map key.

Validator 0.21 serializes rejected values and range bounds before returning
an error. If an integer can fall outside `i64::MIN` through `u64::MAX`, enable
`serde_json = { version = "1", features = ["arbitrary_precision"] }` in your
app to prevent a panic during validation. Cargo enables this feature for
all users of the same `serde_json` version. Test decimal inputs such as
`1.25` with `untagged` enums, internally tagged enums and `flatten` fields.
These can fail to deserialize when the feature is on.

## Handle database errors

Enable `sqlx` on `kelson-error` and use sqlx 0.9. In a repository function that
returns `kelson_error::Result<T>`, use `.fetch_one(pool).await?`. You can check
the mapping without a database.

```rust
use kelson_error::{Error, Kind};

let missing = Error::from(sqlx::Error::RowNotFound);
assert_eq!(missing.kind(), Kind::NotFound);
assert_eq!(missing.code(), "kelson.not_found");
assert_eq!(Error::from(sqlx::Error::PoolTimedOut).status(), 503);
```

If clients need `order.not_found`, use `.fetch_optional(pool).await?` and pass
the resulting option to `.ok_or(OrderError::NotFound { id })?`.

The kind of a constraint violation depends on what usually causes it.

| Violation | Result |
| --- | --- |
| Unique | `kelson.already_exists` (409) |
| Foreign key, exclusion | `kelson.failed_precondition` (400) |
| Not null, check | `kelson.internal` (500), logged at ERROR, with `Retry::Never` for handlers |

A not-null or check violation usually means that the application wrote a row it
should have rejected. If your schema uses a check constraint to validate user
input, match its name and return your own error. Only the PostgreSQL driver
reports constraint names. With SQLite or MySQL, check the input before writing
it.

```rust
use kelson_error::Error;

#[derive(Debug, Error)]
enum OrderError {
    #[error(InvalidArgument, "the quantity must be positive")]
    BadQuantity,
}

// In the repository function: `query.execute(pool).await.map_err(order_error)?`.
fn order_error(error: sqlx::Error) -> kelson_error::Error {
    match error.as_database_error() {
        Some(database) if database.constraint() == Some("orders_qty_check") => {
            OrderError::BadQuantity.into()
        },
        _ => error.into(),
    }
}

assert_eq!(order_error(sqlx::Error::RowNotFound).status(), 404);
```

For other database errors, Kelson checks the five-character SQLSTATE.

| SQLSTATE | Result |
| --- | --- |
| Classes `08` (except `08P01`) and `53`, or `57P01`, `57P02`, `57P03` | `kelson.unavailable` (503) |
| `40001` (serialization failure), `40P01` (deadlock) | `kelson.aborted` (409) |
| Other or missing | `kelson.internal` (500) |

A lost connection can leave a write's outcome unknown. Check whether it
committed before repeating it. For a deadlock or serialization failure, retry
the whole transaction. PostgreSQL uses `57014` for both a statement timeout
and a manual cancellation, so it stays `kelson.internal`. So does `08P01`,
which a query with a missing bound value also causes.

If the source chain contains `sqlx::Error::Database`, `Error::report` and
`format!("{error:#}")` use the database category and code, such as
`UniqueViolation (23505)`, in place of the chain. Context strings are logged as written. Keep
`error.to_record()` and the original sources private. Recording a boxed
error as a `dyn std::error::Error` logs its sources too, and with them the
driver's message and submitted values.

## Keep operational details in logs

Add context where you know what the application was doing. A file read failure
becomes `kelson.internal`. Clients see a generic 500 message.

```rust
use kelson_error::{Context, Result};

fn read_config(path: &str) -> Result<String> {
    std::fs::read_to_string(path).context("loading order configuration")
}
```

Use `format!("{error:#}")` to inspect the context and cause chain. Keep
credentials out of context strings.

## Test error codes

Enable `testkit` on your dev-dependency. Put the uniqueness check in the crate
that defines your errors. The assertion accepts a borrowed result, so you can
check the status in the same test.

```rust
use kelson_error::{Error, Result};

#[derive(Debug, Error)]
enum CartError {
    #[error(NotFound, "empty cart")]
    Empty,
}

let result: Result<()> = Err(CartError::Empty.into());
kelson_error::assert_code!(result.as_ref(), CartError::EMPTY);
assert_eq!(result.unwrap_err().status(), 404);
```

Add `#[cfg(test)] kelson_error::assert_unique_codes!();` once at module scope.
An integration test must link every library it checks, for example with
`use my_app as _;`.

## Documentation

- [API documentation](https://docs.rs/kelson-error)
- [Application errors guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/errors.md)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
