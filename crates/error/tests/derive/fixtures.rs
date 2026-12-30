//! Errors shared by the derive tests.

use std::{io, time::Duration};

use kelson_error::Error;

#[derive(Debug, Error)]
pub enum OrderError {
    #[error(
        FailedPrecondition,
        "order {order_id} is already shipped",
        help = "cancel shipment {order_id} first"
    )]
    AlreadyShipped { order_id: String },

    #[error(Internal, "order storage failed for {order_id}")]
    Storage {
        order_id: String,
        #[source]
        source: io::Error,
    },

    #[error(
        InvalidArgument,
        "email {email} is not allowed",
        message = "the email is not allowed"
    )]
    BadEmail {
        #[error(skip)]
        email: String,
    },

    #[error(transparent)]
    Payment(#[from] PaymentError),
}

#[derive(Debug, Error)]
#[error(Unavailable)]
pub enum PaymentError {
    #[error("payment provider timed out", retry = never, status = 502)]
    Timeout {
        #[error(retry_after)]
        after: Duration,
    },
}

// Tests outside this module use both the code constant and the wrapping helper.
#[derive(Debug, Error)]
pub enum ExportError {
    #[error(Internal, "rename {from} to {to} failed")]
    Rename {
        from: String,
        to: String,
        #[source]
        source: io::Error,
    },
}
