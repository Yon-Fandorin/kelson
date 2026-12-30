# Application errors

[All guides](../README.md)

## Try the order service

[Clone the repository](../README.md#run-the-repository-examples) and run the
[axum example](../../../crates/error/examples/orders.rs) from its root with
Rust 1.101 or later. It sends three requests through a router in memory.

```sh
cargo run -p kelson-error --features axum --example orders
```

```text
GET /orders/42 -> 200 OK
shipped
GET /orders/99 -> 404 Not Found
{"code":"order.not_found","detail":"order 99 not found","help":"check the order number"}
GET /orders/abc -> 400 Bad Request
{"code":"kelson.invalid_request","detail":"The path parameters are not valid."}
```

The handler returns the 404. The path extractor returns the 400 before the handler
runs. See the [error examples](../../../crates/error/README.md) for cancellation,
[translation](../../../crates/error/README.md#translate-an-error), request validation,
database errors, and tests.

## Use it in your app

Outside the clone, run `cargo new --lib shop`. In `shop/Cargo.toml`, replace the empty
`[dependencies]` section with the following. Keep the name `kelson-error` so
generated code can find it.

```toml
[dependencies]
kelson-error = "0.1"

[dev-dependencies]
kelson-error = { version = "0.1", features = ["testkit"] }
```

Replace `shop/src/lib.rs` with this code. The default `derive` feature gives
`OrderError::NotFound` the code `order.not_found` and the constant
`OrderError::NOT_FOUND`.

```rust
use kelson_error::{Error, Result};

#[derive(Debug, Error)]
pub enum OrderError {
    #[error(NotFound, "order {id} not found")]
    NotFound { id: u64 },
}

pub fn order_status(id: u64) -> Result<&'static str> {
    kelson_error::ensure!(id == 42, OrderError::NotFound { id });

    Ok("shipped")
}

#[cfg(test)]
kelson_error::assert_unique_codes!();

#[test]
fn missing_order() {
    kelson_error::assert_code!(order_status(99), OrderError::NOT_FOUND);
}
```

Run `cargo test` in `shop`. The two tests check the missing order's code and
whether any linked error types share a code.

Put the uniqueness check in the crate that defines your errors. If you use a separate
`tests/codes.rs` file, add `use my_app as _;` for each library that defines errors,
replacing `my_app` with its crate name. The test can only check linked crates.

Not every error needs a code. Errors that stay inside your app can use `thiserror`
or a plain enum. See [converting internal errors](../../../crates/error/README.md#convert-internal-errors)
for when to use which and how to give them a code on the way out.

If `lookup` returns `std::result::Result<T, Box<OrderError>>`, use
`lookup().map_err(|err| Error::from_boxed(err))?` to keep the registered
code and retry policy. Applying `?` directly classifies the unregistered box
as `kelson.internal`, which hides the message and defaults to handler retries
with backoff. For `Box<dyn std::error::Error + Send + Sync>`, use
`lookup().map_err(Error::from_boxed)?`. Direct `?` on that result will not compile.

For an axum handler, add `features = ["axum"]` to the regular dependency.
Return `kelson_error::Result<T>` and import `Path`, `Query`, and `Json` from
`kelson_error` to give extraction failures the same response format. In a
standalone axum router, axum's own extractors keep their original responses.
The [Kelson HTTP layer](../../../crates/http/README.md) replaces common rejection bodies.

**Check what clients can see.** For public errors, `message = ".."` changes the response
text. Named fields still become arguments, even if the message omits them.
The derive excludes sources, backtraces and fields marked with `skip`, `retry_after`
or `violations`.
Mark private fields with `#[error(skip)]`. Field violations include their arguments
in `errors[].args` by default. Keep secrets out of both violations and logs.

See the [`kelson-error` API documentation](https://docs.rs/kelson-error) for
derive options and renderer examples.

## Publish an error code table

Generate the Markdown table and example responses in a binary that links your
error types. Publish the page with each code as its heading ID.

```rust
use kelson_error::{Renderer, docs};

std::fs::write("errors.md", docs::error_codes_markdown())?;
let renderer = Renderer::new().with_docs_url("https://example.com/errors#{code}");
```

Pass `renderer` to `Http::renderer` or `init_http_renderer`. The Problem Details
`type` field then links to the entry for each code, such as
`https://example.com/errors#order.not_found`.

## Document errors in OpenAPI

In `shop`, add `utoipa = "6"` to `[dependencies]` and set
`features = ["axum", "utoipa"]` on `kelson-error`. Add this handler below
`order_status`. Set the media type explicitly because utoipa defaults to
`application/json` for structs.

```rust
use kelson_error::{Path, Problem};

#[utoipa::path(
    get, path = "/orders/{id}",
    params(("id" = u64, Path)),
    responses(
        (status = 200, description = "Order status", body = String),
        (status = 400, description = "Invalid ID",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "Order not found",
            body = Problem, content_type = "application/problem+json"),
    )
)]
pub async fn get_order(Path(id): Path<u64>) -> kelson_error::Result<&'static str> {
    order_status(id)
}

#[derive(utoipa::OpenApi)]
#[openapi(paths(get_order))]
pub struct Api;
```

Call `Api::openapi()` with `utoipa::OpenApi` in scope to get the document.
Only `code` and `detail` are required in `Problem`. Field violations appear in `errors`.
If you use `Renderer::with_body`, document your own body with `application/json`.
