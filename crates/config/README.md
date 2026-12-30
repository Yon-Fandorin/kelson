# kelson-config

Load settings from TOML files and environment variables. Decode them into
Rust structs and validate each section or the whole file.

Add this dependency to `Cargo.toml`. You need Rust 1.101 or later.

```toml
[dependencies]
kelson-config = "0.1"
```

The features are optional and off by default. Enable `yaml` or `json` to read
files in that format, or `schema` to generate JSON Schema for editors such as
Taplo.

```rust
use kelson_config::{Config, Diagnostic, serde::Deserialize, validator::Validate};

#[derive(Deserialize, Validate)]
#[serde(crate = "kelson_config::serde")]
#[validate(crate = "kelson_config::validator")]
struct Shop {
    #[validate(range(min = 1))]
    max_orders: u16,
}

fn main() -> Result<(), Diagnostic> {
    let settings = Config::new().default_value("shop.max_orders", 10).load()?;
    let shop = settings.section::<Shop>("shop")?;
    println!("order limit: {}", shop.value.max_orders);

    Ok(())
}
```

With no files or environment settings, `cargo run` prints `order limit: 10`.
In a POSIX shell, run `KELSON__SHOP__MAX_ORDERS=50 cargo run` to print
`order limit: 50`. With `0`, the range check fails and the error names the
variable and the key. Check `shop.warnings` for misspelled keys.

To read all settings into one struct, call
[`extract`](https://docs.rs/kelson-config/latest/kelson_config/struct.Settings.html#method.extract)
in place of `section`.

## Where values come from

Later sources replace earlier values. Tables merge by key. Arrays replace
earlier arrays in full.

1. `default_value`
2. `kelson.toml`, if present
3. `kelson.{profile}.toml`, when `profile` or `KELSON_PROFILE` selects one. The
   file must then exist.
4. `KELSON__` environment variables, with `__` between key parts
5. `override_value` or `override_option`

Use `override_option("shop.max_orders", max_orders)` for an optional argument.
`None` keeps the previous value.

`name("orders")` reads `orders.toml`, `ORDERS_PROFILE` and `ORDERS__` variables
in place of the `kelson` ones. `file` and `optional_file` read one file at a path
in place of steps 2 and 3, with a profile file next to it. A relative path starts
at `directory`, the current directory by default. An application that reads or
parses its settings itself passes them to `file_text` or `parsed_file`. With the
`yaml` feature, a path that ends in `.yaml` or `.yml` is read as YAML, and with
the `json` feature, one that ends in `.json` is read as JSON. `format` names the
format of a path without an extension.

Use `without_environment()` to ignore variables in settings, profile selection
and references such as `${NAME}`. An explicit `profile` still applies.

A variable is read as the type of the field that takes it, so `0012` stays `0012`
in a `String` field. Where serde does not know the type, as in a `flatten` field,
it is an integer, a boolean or a string.

## References

`load` expands references in strings left after merging, even in sections you
never read. For a `KELSON__` variable, it parses TOML double quotes first.
`without_references` disables expansion but still parses those quotes.

| Reference | Replaced with |
| --- | --- |
| `${NAME}` | The environment variable, which must be set |
| `${NAME:-default}` | The variable, or `default` if it is missing or empty |
| `${NAME:?message}` | The variable. If it is missing or empty, the load fails with `message`. |
| `${file:path}` | The file's contents without one trailing line ending |

A string that is one reference also decodes into a number or boolean field, so
`port = "${PORT:-8080}"` works. `$${NAME}` becomes the text `${NAME}`.
Use `password = "${DB_PASSWORD}"` to keep quotes and references in `DB_PASSWORD`
literal. Declare the field as `SecretString` to hide it from `Debug` output.
`kelson-config` re-exports `SecretString` and `EmptySecret` from [`kelson-secret`](https://docs.rs/kelson-secret).

A file reference can read any regular file the process can open. Only load
trusted settings, or call `without_references()` before `load()`. Referenced
files must contain UTF-8 text, fit within 1 MiB and still have content after
removing one trailing line ending.

## Limits

- `kelson.toml` and the profile file are read from one directory, the current
  one by default. Parent directories are not searched.
- A load is a snapshot. Call `load` again to reread the files.

## Documentation

- [API documentation](https://docs.rs/kelson-config)
- [Configuration guide](https://github.com/Yon-Fandorin/kelson/blob/main/docs/guides/service/config.md)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
