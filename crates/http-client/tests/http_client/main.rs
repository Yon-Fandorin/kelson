//! Checks the client against servers on the loopback interface.

#![expect(clippy::unwrap_used, reason = "helpers of tests may panic")]

mod body;
mod client;
mod examples;
mod oauth2;
mod rate_limit;
mod resend;
mod secrets;
mod sign_in;
mod sse;
mod support;
mod tokens;
mod unauthorized;
