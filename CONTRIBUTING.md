# Contributing to kelson

## Local checks

Use the Rust toolchain in `rust-toolchain.toml`. Formatting also needs
`nightly-2026-11-19` with the `rustfmt` component.

Install [hk](https://hk.jdx.dev), [taplo](https://taplo.tamasfe.dev),
[typos](https://github.com/crate-ci/typos) and
[cargo-deny](https://embarkstudios.github.io/cargo-deny/) 0.22.3.

Run `cargo fetch --locked` when you first get `Cargo.lock` and when it changes.
The license and source checks run offline and need dependencies for all targets.

Run `hk check --all` before opening a pull request. It checks TOML formatting
and spelling. For Rust crates it also runs rustfmt, Clippy, tests, rustdoc
and cargo-deny (licenses, bans and sources).
Run `hk fix --all` to apply formatting.

## Public API

Document errors and any conditions that can cause a panic.
Mark enums that may gain variants, and structs with public fields that may gain
fields, with `#[non_exhaustive]`.
List breaking changes in the pull request.
