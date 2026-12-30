# Contributing to Kelson

## Before you start

- To report a bug or suggest a feature,
  [open an issue](https://github.com/Yon-Fandorin/kelson/issues/new/choose).
- Report a security problem privately, as [SECURITY.md](SECURITY.md) describes.
- Send a small fix as a pull request right away. For a new feature or a change to the
  public API, open an issue first so that we can agree on the shape.

## Set up

Install [rustup](https://rustup.rs) and a C compiler, then clone the repository. Cargo
installs the pinned Rust version on first use. The checks also need
[hk](https://hk.jdx.dev), [taplo](https://taplo.tamasfe.dev),
[typos](https://github.com/crate-ci/typos),
[cargo-deny](https://embarkstudios.github.io/cargo-deny/) and a nightly formatter.

```sh
cargo install --locked hk taplo-cli typos-cli cargo-deny@0.22.3
rustup toolchain install nightly-2026-11-19 --component rustfmt
cargo fetch --locked
hk install
```

`hk install` adds the Git hooks to your clone. Run `cargo fetch --locked` again when
`Cargo.lock` changes, because some checks work offline.

## Make a change

1. Create a branch from `main`. In this repository its name starts with a commit type,
   such as `feat/` or `fix/`.
2. Put the change in the crate that owns the feature. The `kelson` crate only connects
   the other crates, and they never depend on it.
3. Add a test for the new behavior, and update the guide or README that describes it.
4. If behavior changes, add a line to [CHANGELOG.md](CHANGELOG.md). For a breaking
   change, include migration steps.
5. Run `hk check --all`.
6. Open a pull request. It becomes one commit on `main`, so give it a title in the
   [Conventional Commits](https://www.conventionalcommits.org) form, such as
   `fix(config): report the line of a missing key`.

Write code comments and documentation in English, in complete sentences.

## Checks

| Command | What it does |
| --- | --- |
| `cargo test -p kelson-config --all-features` | Tests one crate while you work |
| `hk fix --all` | Formats Rust and TOML files |
| `hk check --all` | Runs everything that the hooks run |

The `pre-commit` hook checks formatting, spelling and Clippy lints. The `pre-push` hook
adds the tests, both templates, the documentation, and the licenses and sources of
dependencies.

When the dependency check fails, `cargo deny --frozen check licenses bans sources` shows
where each dependency comes from. Security advisories are a separate check because they
need network access: `cargo deny --locked check advisories`.

Some changes need [more checks](#checks-for-specific-parts).

## Public API

Follow these rules when you add or change a public item.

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

## Checks for specific parts

Run these when you change the part they cover. Only the template check is part of `hk check --all`.

### `kelson-message`

Run `./check-postgres.sh`. It needs Docker with a local `postgres:18.6` image. To use
your own server instead, set `KELSON_POSTGRES_URL` to a superuser URL on an isolated
PostgreSQL 16+ test server.

### `kelson-websocket` and `kelson-jsonrpc`

The browser tests need a WebDriver. The commands are at the top of the
[WebSocket tests](crates/websocket/tests/web/main.rs) and the
[JSON-RPC tests](crates/jsonrpc/tests/web/main.rs). Both test servers use the same port,
so stop one before you start the other.

### `kelson-ipc`

On Linux, one ignored test checks that both ends reject a peer with a different UID. It
needs `jq`, Docker and a local `postgres:18.6` image. The container runs the test as root
so that it can start a child as UID 65534.

```sh
uds=$(cargo test --locked -p kelson-ipc --test uds --no-run --message-format=json |
    jq -r 'select(.target.name == "uds" and .executable) | .executable')
docker run --rm --pull=never --network=none --read-only --tmpfs /tmp \
    --cap-drop=ALL --cap-add=SETUID -v "$uds:/uds:ro" --entrypoint /uds postgres:18.6 \
    --ignored --exact both_ends_reject_a_different_uid_and_the_listener_accepts_again
```

### Templates

Run `hk check --all --step templates` to check only the templates. It builds and tests
both templates against the crates in your clone and does not need cargo-generate.

The manifests are named `Cargo.toml.liquid` because Cargo reads every `Cargo.toml` of a
Git dependency and would report the placeholder in the package name as an error.
cargo-generate drops the `.liquid` suffix.

## License

Unless you state otherwise, any contribution you submit for inclusion in Kelson is
licensed under both the [Apache License, Version 2.0](LICENSE-APACHE) and the
[MIT license](LICENSE-MIT), without any additional terms.
