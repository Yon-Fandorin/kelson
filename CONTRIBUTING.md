# Contributing to kelson

## Local checks

The hk hooks in `hk.pkl` run the following checks locally.

| Hook | Checks |
| --- | --- |
| `pre-commit` | nightly rustfmt, Clippy with warnings denied, taplo (TOML format), typos (spelling) |
| `pre-push` | the above, plus tests, builds and tests of both templates, rustdoc with warnings denied, and cargo-deny checks for licenses, bans, and sources |

The hooks need [hk](https://hk.jdx.dev), [taplo](https://taplo.tamasfe.dev),
[typos](https://github.com/crate-ci/typos), and
[cargo-deny](https://embarkstudios.github.io/cargo-deny/) on `PATH`.
Install cargo-deny with `cargo install --locked cargo-deny --version 0.22.3` and the
formatter with `rustup toolchain install nightly-2026-11-19 --component rustfmt`.
Install the hooks once per clone with `hk install`. Run all hook checks with
`hk check --all` and apply formatting with `hk fix --all`.

The cargo-deny step reads every target's dependencies without network access, and a
normal build downloads only the host's. Run `cargo fetch --locked` after cloning and
whenever `Cargo.lock` changes to cache dependencies for all targets. Before working
offline, also run `hk check --all` once to cache the hk configuration. Both `hk check` and
`pre-push` check licenses, bans, and sources across all workspace features when
dependencies or policy change. Run `cargo deny --frozen check licenses bans sources`
to see the full dependency paths without accessing the network or changing `Cargo.lock`.

Run `cargo deny --locked check advisories` separately while online to update the
RustSec database and check for advisories. The hooks do not need this database.

The hooks lint the browser libraries and tests for `kelson-websocket` and
`kelson-jsonrpc`. Run the [WebSocket tests](crates/websocket/tests/web/main.rs)
and [JSON-RPC tests](crates/jsonrpc/tests/web/main.rs) in a browser with a
WebDriver. Run the `web_test_server` example for `kelson-websocket` and
`jsonrpc_web_test_server` for `kelson-jsonrpc`. Stop one server before
starting the other because they use the same port. Enable `json` for the
WebSocket JSON tests and `websocket` for the JSON-RPC browser tests.

On Linux, run the ignored `kelson-ipc` test with `jq`, Docker and a local
`postgres:18.6` image to check that both ends reject a peer with a different
UID. The container runs the test as root so it can start a child as UID 65534.

```sh
uds=$(cargo test --locked -p kelson-ipc --test uds --no-run --message-format=json |
    jq -r 'select(.target.name == "uds" and .executable) | .executable')
docker run --rm --pull=never --network=none --read-only --tmpfs /tmp \
    --cap-drop=ALL --cap-add=SETUID -v "$uds:/uds:ro" --entrypoint /uds postgres:18.6 \
    --ignored --exact both_ends_reject_a_different_uid_and_the_listener_accepts_again
```

For changes to `kelson-message`, run `./check-postgres.sh` before opening a PR.
Use a local `postgres:18.6` Docker image or set `KELSON_POSTGRES_URL` to a superuser URL
on an isolated PostgreSQL 16+ test server.

## Templates

The manifests under `templates/` are named `Cargo.toml.liquid`. Cargo reads every
`Cargo.toml` of a Git dependency and would print an error for the placeholder in the package
name in each application that depends on kelson that way. cargo-generate drops the
`.liquid` suffix.

Run `hk check --all --step templates` to check formatting, build all targets with
warnings denied and run tests with all features enabled for both `local-app` and
`service`. The step copies each template and the workspace `Cargo.lock` to a
temporary directory. It adds a `[patch.crates-io]` section to each copy so Cargo
builds the crates in this checkout offline. The check does not require cargo-generate.

## Public API

kelson crates are published libraries, so public API changes follow these rules.

- Mark a public enum `#[non_exhaustive]` when new variants may be added later, and a
  public struct with public fields when new fields may be added later. Leave a type
  exhaustive only when its set of values is closed by definition. A struct whose fields
  are all private needs no mark.
- Keep third-party types out of public signatures unless the dependency is part of the
  crate's contract (for example an axum `Router` in `kelson-http`). When a third-party
  type is part of the contract, re-export its crate so callers use a matching version.
- Document `# Errors` on public functions that return `Result` and `# Panics` on public
  functions that can panic. The workspace lints warn when these sections are missing.
- Items under `__private` and other `#[doc(hidden)]` items are for internal use.
  Workspace crates that use them pin the dependency to an exact version with `=`.

## Versioning

All Kelson crates share one version and ship together. Publish dependencies first.

While Kelson is at `0.x`, bump the minor version for a breaking change (for example,
from `0.1.x` to `0.2.0`). Otherwise, bump the patch version.

The following changes break compatibility.

- Removing or changing a public item or Cargo feature.
- Changing a storage format or wire protocol in a way that breaks compatibility
  with an earlier release.
- Raising `rust-version`.

If a PR changes behavior, add a line to [CHANGELOG.md](CHANGELOG.md). For a breaking
change, include migration instructions in the entry.
