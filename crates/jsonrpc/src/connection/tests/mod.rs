#![cfg(all(
    feature = "io",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]

mod budget;
mod detached;
mod refusals;
mod support;
