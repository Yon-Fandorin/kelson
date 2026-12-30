#[cfg(all(
    feature = "ipc",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
mod child;
#[cfg(all(
    feature = "io",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
mod io;
mod settings;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod web;
#[cfg(all(
    feature = "websocket",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
mod websocket;

pub use self::settings::ConnectionBuilder;
