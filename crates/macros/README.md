# kelson-macros

Use the macros through the crates that re-export them.

- `#[derive(Error)]` and `#[register_error]` come from
  [`kelson-error`](https://docs.rs/kelson-error). Keep that dependency under
  its own name so the generated code can find it.
- `texts!` comes from [`kelson-i18n`](https://docs.rs/kelson-i18n). It is behind the `i18n`
  feature, which that crate turns on.
- `#[derive(Event)]`, `#[derive(Command)]` and `#[derive(Request)]` come from
  [`kelson-message`](https://docs.rs/kelson-message).

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)

The plural rules in `cldr/plurals.json`, from which `texts!` writes code, are data of Unicode CLDR
under the [Unicode License v3](https://github.com/Yon-Fandorin/kelson/blob/main/crates/macros/cldr/LICENSE).
