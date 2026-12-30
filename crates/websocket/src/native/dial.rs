mod client_stream;
mod connector;
mod destination;
mod tcp;
#[cfg(feature = "rustls")]
mod tls;

pub use self::{
    client_stream::ClientStream,
    connector::{Connector, connect},
};
