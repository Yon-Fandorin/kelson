//! Calls the router directly in most tests and uses a loopback listener to check
//! [`Http::serve`](kelson_http::Http::serve) and HTTP/1.1 connection closure.

#![cfg(test)]

mod access;
mod body;
#[path = "../support/chain.rs"]
mod chain;
mod chunks;
mod compression;
mod connection_limit;
mod context;
mod header_limits;
mod header_timeout;
#[path = "../support/headers.rs"]
mod headers;
mod health;
mod layer;
mod request_id;
mod response;
mod serve;
mod shutdown;
mod support;
mod tcp;
mod timeout;
mod trace;
mod unread;
