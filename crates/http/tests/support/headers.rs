use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    response::Response,
};
use kelson_error::{builtin, testkit::assert_problem};

pub const ORIGINAL_BODY: &str = "original body";
pub const FILLED_HEADER_PREFIX: &str = "x-fill-";
// The most names that a `HeaderMap` of http 1.6.0 can hold.
pub const HEADER_MAP_CAPACITY: usize = 24_576;
// Almost a full map, far over every response limit.
pub const NEARLY_FULL_NAMES: usize = 24_572;

// Preallocates the map and fills only the requested number of names.
pub fn limit_headers(capacity: usize, header_names: usize) -> HeaderMap {
    let mut headers = HeaderMap::with_capacity(capacity);
    for index in 0..header_names {
        headers.insert(filled_name(index), HeaderValue::from_static("filled"));
    }

    assert_eq!(headers.keys_len(), header_names);
    assert_eq!(headers.capacity(), capacity);

    headers
}

pub fn fill_headers(headers: &mut HeaderMap) {
    const RAW_CAPACITY_LIMIT: usize = 1 << 15;

    assert!(!headers.contains_key("x-request-id"));
    let saturated = (0..RAW_CAPACITY_LIMIT).any(|index| {
        headers
            .try_insert(filled_name(index), HeaderValue::from_static("filled"))
            .is_err()
            && headers.keys_len() == HEADER_MAP_CAPACITY
    });

    assert!(saturated);
    assert_eq!(headers.keys_len(), HEADER_MAP_CAPACITY);
    assert_eq!(headers.capacity(), HEADER_MAP_CAPACITY);
}

pub fn filled_name(index: usize) -> HeaderName {
    let name = format!("{FILLED_HEADER_PREFIX}{index}");

    HeaderName::from_bytes(name.as_bytes()).unwrap()
}

pub fn assert_saturation_problem(response: &Response<Bytes>) {
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_problem(response, builtin::INTERNAL);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(!String::from_utf8_lossy(response.body()).contains(ORIGINAL_BODY));
    assert!(
        response
            .headers()
            .keys()
            .all(|name| !name.as_str().starts_with(FILLED_HEADER_PREFIX))
    );
}

pub fn assert_known_request_id(response: &Response<Bytes>) {
    assert_eq!(response.headers().get_all("x-request-id").iter().count(), 1);
    assert_eq!(response.headers()["x-request-id"], "known-id");
}
