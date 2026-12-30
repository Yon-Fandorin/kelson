use kelson_error::{Error, Kind};

pub fn not_found() -> Error {
    Error::new(Kind::NotFound, "order.not_found")
        .arg("order_id", "o-1")
        .with_public_message("order o-1 not found")
        .with_help("check the id")
}
