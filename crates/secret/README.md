# kelson-secret

Use `SecretString` for a password or token that must stay out of `Debug` output.
Both `SecretString::try_from` and `str::parse` preserve whitespace and
reject the empty string with `EmptySecret`.

```toml
[dependencies]
kelson-secret = "0.1"
```

```rust
use kelson_secret::{EmptySecret, SecretString};

fn main() -> Result<(), EmptySecret> {
    let token = SecretString::try_from("example")?;
    assert_eq!(format!("{token:?}"), "[REDACTED]");
    assert_eq!(token.expose_secret(), "example");
    Ok(())
}
```

Each clone holds another copy of the plaintext. Keep the result of
`expose_secret()` out of logs. `SecretString` implements neither `Display` nor
`Serialize`.

## Features

Both features are off by default.

- `serde` reads nonempty strings from formats such as JSON, TOML and YAML.
  Parse errors from the format can include the input.
- `schemars` describes the value as a string in JSON Schema. The type checks
  for empty strings at construction time.

## Documentation

- [API documentation](https://docs.rs/kelson-secret)
- [Settings guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/config.md)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
