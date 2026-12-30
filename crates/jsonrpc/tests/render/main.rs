//! Checks JSON-RPC error data from public renderings.

#![cfg(test)]
#![cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]

mod arg_types;
mod bodies;
mod text;
mod translations;
