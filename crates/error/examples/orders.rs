//! Tries a valid order, a missing order, and an invalid ID without opening a network socket.

use std::io::{self, Write};

use kelson_error::{
    Error, Path, Renderer, ResponseField, Result,
    axum::{
        Router,
        body::{Body, to_bytes},
        http::Request,
        routing::get,
    },
    init_http_renderer,
};
use tower::ServiceExt;

#[derive(Debug, Error)]
enum OrderError {
    #[error(NotFound, "order {id} not found", help = "check the order number")]
    NotFound { id: u64 },
}

fn find_order(id: u64) -> Result<&'static str, OrderError> {
    match id {
        42 => Ok("shipped"),
        _ => Err(OrderError::NotFound { id }),
    }
}

async fn order_status(Path(id): Path<u64>) -> Result<&'static str> {
    let status = find_order(id)?;

    Ok(status)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    init_http_renderer(Renderer::new().include([ResponseField::Help]))?;
    let app = Router::new().route("/orders/{id}", get(order_status));

    for path in ["/orders/42", "/orders/99", "/orders/abc"] {
        let request = Request::get(path).body(Body::empty())?;
        let response = app.clone().oneshot(request).await?;
        let status = response.status();
        let body = to_bytes(response.into_body(), 4096).await?;
        writeln!(
            io::stdout(),
            "GET {path} -> {status}\n{}",
            String::from_utf8_lossy(&body)
        )?;
    }

    Ok(())
}
