mod decode;
mod encode;
mod error;
mod limit;

#[cfg(all(
    feature = "io",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
pub use self::decode::decode_within;
pub use self::{
    error::CodecError,
    limit::{InvalidMessageLimit, MAX_MESSAGE_SIZE, MessageLimit, decode, encode},
};
