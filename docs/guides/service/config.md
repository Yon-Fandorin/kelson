# Configuration

[All guides](../README.md)

## Load application settings

Use Rust 1.101 or later. Run `cargo new --bin settings` and add this line
under `[dependencies]` in `settings/Cargo.toml`.

```toml
kelson-config = "0.1"
```

Create `settings/kelson.toml`.

```toml
[shop]
max_orders = 100
```

Replace `settings/src/main.rs` with this code.

```rust
use kelson_config::{Config, Diagnostic, serde::Deserialize, validator::Validate};

#[derive(Deserialize, Validate)]
#[serde(crate = "kelson_config::serde")]
#[validate(crate = "kelson_config::validator")]
struct ShopConfig {
    #[validate(range(min = 1))]
    max_orders: u16,
}

fn main() -> Result<(), Diagnostic> {
    let settings = Config::new().load()?;
    for warning in settings.unknown_sections(&["shop"]) {
        eprintln!("{warning}");
    }

    let shop = settings.section::<ShopConfig>("shop")?;
    for warning in shop.warnings {
        eprintln!("{warning}");
    }

    println!("Order limit = {}", shop.value.max_orders);

    Ok(())
}
```

Unset `KELSON_PROFILE` and all `KELSON__` variables. Run `cargo run` in `settings`
to print `Order limit = 100`. In a POSIX shell, try
`KELSON__SHOP__MAX_ORDERS=0 cargo run`.
The error identifies `KELSON__SHOP__MAX_ORDERS`, `shop.max_orders` and the failed
range check. Use a positive value up to 65535 or unset the variable to use the file.

To explain a rule, use `#[validate(range(min = 1, message = "allow at least one order"))]`
or `ValidationError::with_message`. The message appears in diagnostics, including
logs and on-screen errors. Keep values and secrets out of it. Kelson leaves out
the rejected value and rule parameters.

The field type determines how to read an unquoted variable. A `String` or
`SecretString` field keeps `0012` or `true` as written. If a `KELSON__` value
is a double-quoted TOML string, Kelson parses it before expanding references.

For `Option<Duration>`, use `#[serde(default, with = "humantime_serde")]` with
[`humantime-serde`](https://docs.rs/humantime-serde/). It accepts
[combined units](https://docs.rs/humantime/latest/humantime/fn.parse_duration.html)
such as `"2h 37min"`. `kelson_config::deserialize_duration` takes a single unit.

TOML integers must fit in `i64`. The parser reads decimals as `f64`. A field can
use a narrower type. Defaults and overrides also accept unsigned integers up to
`u64::MAX`. After merging, `load` checks that values stored as integers fall
between `i64::MIN` and `u64::MAX` and reports the source and key on failure.
Quote large identifiers in YAML because the parser can read them as floating-point
numbers and lose precision.

If one struct describes all your settings, call `settings.extract::<MyConfig>()`
to read them together. Put `#[validate(nested)]` on each field whose type has
rules. With ordinary named structs, `extract` warns about unknown keys. Maps,
`flatten` and untagged enums can consume keys silently. Use `unknown_sections`
to check a fixed list of top-level names. The documentation of
[`Settings::extract`](https://docs.rs/kelson-config/latest/kelson_config/struct.Settings.html#method.extract) has an example.

## Which value wins

`load` merges these sources in order. Later values win. Tables merge by key
and arrays replace earlier arrays in full.

1. Defaults set with `default_value`.
2. `kelson.toml`, if it exists.
3. `kelson.{profile}.toml`, required when you select a profile with `profile`
   or `KELSON_PROFILE`. An explicit `profile` wins.
4. Environment variables such as `KELSON__SHOP__MAX_ORDERS`.
5. Values set with `override_value` or `override_option`.

For an optional command-line argument `max_orders: Option<u16>`, use
`Config::new().override_option("shop.max_orders", max_orders)`. A missing
argument keeps the previous value. Passing `None` to `override_value` clears it.

If you remove `max_orders` and leave `[shop]`, the error points to the line
with `[shop]`. For example, `eprintln!("{error}")` can print
`kelson.toml:1 (shop.max_orders): missing required key`. In an array of tables,
the error points to the entry that needs the key.

This works when one file supplied the entire enclosing table. For a top-level key
that `extract` misses, the table is all the settings. With `parsed_file`, and for
a top-level key in a TOML file, you get the file name without a line number. If
the table has mixed sources, comes only from variables, defaults or overrides,
or the whole section is missing, you get `merged settings` without a line
number.

If a rule on the whole struct fails, `extract` leaves the key empty and names
the source that supplied all the settings. Mixed sources give `merged settings`.

Each example below starts from the first program.

## Read a development .env file

Add `dotenvy = "0.15"` to the dependencies above. Put
`KELSON__SHOP__MAX_ORDERS=25` in `settings/.env` and keep it out of Git.

If the app can change its process environment, put this line at the start of
`main`, [before starting any threads](https://doc.rust-lang.org/std/env/fn.set_var.html#safety)
or an async runtime.

```rust
dotenvy::dotenv().ok();
```

`dotenv` searches the current directory and its parents and keeps existing
variables. `.ok()` ignores all errors, including a malformed file.

To leave the process environment unchanged, read the file into the builder.
Change the return type of `main` to `Result<(), Box<dyn std::error::Error>>`,
remove the `Diagnostic` import and replace the `let settings` line.

```rust
let mut vars = Vec::new();
match dotenvy::from_path_iter(".env") {
    Ok(file) => {
        for entry in file {
            let (name, value) = entry.map_err(|_| "cannot read .env")?;
            vars.push((name, std::ffi::OsString::from(value)));
        }
    }
    Err(error) if error.not_found() => {}
    Err(error) => return Err(error.into()),
}

for (name, value) in std::env::vars_os() {
    if let Ok(name) = name.into_string() {
        vars.push((name, value));
    }
}

let settings = Config::new().environment(vars).load()?;
```

Single quotes in `.env` stop `dotenvy` from expanding `$`. Kelson still expands
references in `KELSON__` values. `environment` takes the last value for each name
without changing the process environment.

Run `cargo run` to see 25, or `KELSON__SHOP__MAX_ORDERS=50 cargo run`
to see 50. With neither the variable nor the file, you still get 100 from
`kelson.toml`.

## Choose your own names and files

`name` puts your application's name in place of `kelson`.
`Config::new().name("shop")` reads `shop.toml`, `shop.{profile}.toml`,
`SHOP_PROFILE` and `SHOP__` variables.

To let the user choose the file, replace the original `let settings` line.

```rust
let config = Config::new().name("shop");
let config = match std::env::var_os("SHOP_CONFIG") {
    Some(path) => config.file(path),
    None => config.optional_file("/etc/shop/config.toml"),
};

let settings = config.load()?;
```

`file` fails the load if nothing is at the path, and `optional_file` does not.
With a profile, `load` also reads the file next to the chosen one, such as
`config.test.toml` for `config.toml`. To try it with the file from above, run
`SHOP_CONFIG=kelson.toml cargo run`, which prints `Order limit = 100`.

A relative path starts at `directory`, the current directory by default. An
application that sets `directory` and also takes a path from its command line
makes that path absolute first, for example with `std::path::absolute`.

## Read the file yourself

`load` follows links and reads a file of any size. An application that has other
rules reads the file itself and passes the text with its path. Diagnostics name
that path and give line numbers.

To accept regular files up to 1 MiB, add `kelson-fs = "0.1"` under
`[dependencies]` in `Cargo.toml`. Change the return type of `main` to
`Result<(), Box<dyn std::error::Error>>`, remove the `Diagnostic` import and
replace the `let settings` line with these lines.

```rust
let bytes = kelson_fs::read_file("kelson.toml", 1024 * 1024)?;
let text = std::str::from_utf8(&bytes)?;
let settings = Config::new().file_text("kelson.toml", text).load()?;
```

For a format that the crate does not read, parse the text and pass the result to
`parsed_file` with a name for diagnostics. They give no line numbers.
Check what your parser puts in its own errors, because they can quote a secret.
A `None` or `null` from your parser preserves a table in the defaults. Otherwise,
an `Option` field reads it as `None`, even at the top level. Calling `section` on
that key reads it as an empty table.

The [`json` feature](#use-json) reads JSON for you. This example uses JSON only
because it is short. Replace `kelson-fs` with `serde_json = "1"` in `Cargo.toml` and
the three lines above with these.

```rust
let text = r#"{"shop":{"max_orders":100}}"#;
let values: serde_json::Value = serde_json::from_str(text)?;
let settings = Config::new().parsed_file("shop.json", &values).load()?;
```

If any dependency enables the `arbitrary_precision` feature of `serde_json`, numbers in
`values` fail with `wrong type`. Parse into a struct that derives `Deserialize` and
`Serialize`, and pass that instead.

Neither method reads a profile file.

## Use YAML

Turn on the `yaml` feature to read a path that ends in `.yaml` or `.yml` as YAML.
Replace the dependency in `Cargo.toml`.

```toml
kelson-config = { version = "0.1", features = ["yaml"] }
```

Create `settings/shop.yaml` and load it by its path, because `load` does not look
for `kelson.yaml` by itself.

```yaml
shop:
  max_orders: 100
```

```rust
let settings = Config::new().file("shop.yaml").load()?;
```

The profile file keeps the extension, such as `shop.test.yaml`.

A file without an extension defaults to TOML. To read it as YAML, call
`.format(kelson_config::FileFormat::Yaml)` before `load`. This overrides the
extension of both the base file and the profile file.

`no`, `on` and `0755` are text. An empty value such as `port:` replaces a lower
value that is not a table. An `Option` field reads it as `None`, and a `u16` field
fails, even with `#[serde(default)]`. If no lower layer sets a `tls` table,
`extract` reads `tls: ~` as `None` for `Option<Tls>` and `section("tls")` reads
an empty table. If a lower layer sets the table, both keep it.

Anchors, aliases and merge keys work. Where one mapping writes `<<` twice, the
first wins, so merge several with `<<: [*a, *b]`. Put an anchor inside a section
that you use, because `unknown_sections` reports a top-level key that only holds
anchors.

A key given twice, a number too large for `f64`, a second document that is not
empty and a tag such as `!vault` fail the load. So does a key without the space
after its colon, such as `{port:80}`. Quote a reference inside braces or
brackets, as in `{port: '${PORT}'}`.

## Use JSON

Turn on the `json` feature to read a path that ends in `.json` as JSON. Replace the
dependency in `Cargo.toml`.

```toml
kelson-config = { version = "0.1", features = ["json"] }
```

Create `settings/shop.json` and load it by its path, because `load` does not look
for `kelson.json` by itself.

```json
{"shop": {"max_orders": 100}}
```

```rust
let settings = Config::new().file("shop.json").load()?;
```

The profile file keeps the extension, such as `shop.test.json`. For a path without the
extension, call `.format(kelson_config::FileFormat::Json)` before `load`. Comments,
trailing commas and a key given twice fail the load, and the error names the line.
`null` works as an empty value does in YAML.

## Refer to variables and files

Any string can refer to environment variables and files. After merging, `load`
expands references in the remaining strings, even in sections you never read.

```toml
[db]
password = "${file:/run/secrets/db_password}"
host = "${DB_HOST:-localhost}"
port = "${DB_PORT:-5432}"
```

| Reference | Replaced with |
| --- | --- |
| `${NAME}` | The environment variable, which must be set |
| `${NAME:-default}` | The variable, or `default` if it is missing or empty |
| `${NAME:?message}` | The variable. If it is missing or empty, the load fails with `message`. |
| `${file:path}` | The file's contents |

A string that is one reference, such as `port` above, also decodes into a number
or boolean field. Write `$${NAME}` to keep the text `${NAME}`, for example in a
message template that the application fills in itself.

Kelson expands references in `KELSON__DB__PASSWORD` just as it does in a file.
To keep a password literal, use `password = "${DB_PASSWORD}"` in TOML. Kelson
inserts the value of `DB_PASSWORD` once, leaving quotes and references intact.

Only `${ }` references are replaced. `$NAME`, and `$$` that no `{` follows, stay as
written, so `password = "$DB_PASSWORD"` sets that text as the password. A reference
that gives empty text still sets its key, so `${PORT:-}` does not leave an optional
field unset.

Settings that hold text where `${` must stay, such as prompts or command lines,
turn references off with `without_references`. Every `${` then stays as written,
in every layer. Kelson still parses TOML double quotes in setting variables.

```rust
let settings = Config::new().without_references().load()?;
```

Turn on the `schema` feature of `kelson-config` for `Config::new().schema`. Its
JSON Schema accepts references, so an editor that checks `kelson.toml` against it
does not flag `port = "${DB_PORT:-5432}"`. The main exception is the tag of an
internally or adjacently tagged enum, so write the variant name there. The
documentation of `Config::schema` lists the others.

A default or file path can contain another reference, as in
`${HOST:-${BACKUP_HOST:-localhost}}`. The [reference rules](https://docs.rs/kelson-config/latest/kelson_config/#references)
cover nesting limits and invalid forms.

## Keep secrets out of the settings file

Declare a password as a `kelson_config::SecretString` field. Its `Debug` output
shows `[REDACTED]`. Call `expose_secret()` only where you need the plaintext.
Outside the settings loader, you can use the same type directly from
[`kelson-secret`](../../../crates/secret). Cloning it copies the plaintext.

A relative path in `${file:path}` starts at the directory of `kelson.toml`, or at the
folder of the file that `file`, `optional_file` or `file_text` names. The
file must hold UTF-8 text of at most 1 MiB. Kelson removes one trailing line
ending and rejects an empty result. Save the file without a byte order mark,
which would become part of the value. The reader follows links and skips owner
and permission checks. On Unix, give the service user ownership of secret files
and set mode `0400` or `0600`.
Anyone who can write a setting can make the service read files it can open.
Use `without_references()` for untrusted input.

With Docker Compose, mount a secret and refer to it under `/run/secrets`.

```yaml
services:
  shop:
    image: shop
    secrets: [db_password]

secrets:
  db_password:
    file: ./db_password.txt
```

```toml
[db]
password = "${file:/run/secrets/db_password}"
```

Compose mounts a file secret with the owner and mode that the file has on the
host, so the user in the container needs read access to it. Compose also
replaces `${ }` in its own file, so write `$${file:…}` if you set a `KELSON__`
variable there.

In Kubernetes, mount the Secret and refer to the file of its key.

```yaml
spec:
  securityContext:
    fsGroup: 10001
  containers:
    - name: shop
      image: shop
      volumeMounts:
        - name: db
          mountPath: /etc/shop/secrets
          readOnly: true
  volumes:
    - name: db
      secret:
        secretName: shop-db
        defaultMode: 0440
```

```toml
[db]
password = "${file:/etc/shop/secrets/password}"
```

The service reads the file when it loads settings, so restart it after you change
the Secret.

## Ignore working directory settings in a child process

Clearing the child's environment still leaves `kelson.toml` in its working
directory. To skip both TOML files, replace the original `let settings` line.

```rust
let settings = Config::new()
    .without_files()
    .default_value("shop.max_orders", 10)
    .load()?;
```

The child uses 10 unless `KELSON__SHOP__MAX_ORDERS` supplies another value.
It skips profile selection and validation, even if you call `directory` or
`profile` later. You can still use `${KELSON_PROFILE}` in a string.

To use only defaults and overrides, also call `.without_environment()` before
`load`. A remaining `${NAME}` then reports a missing variable. On its own,
`without_environment` ignores `KELSON_PROFILE` but keeps the base file and any
explicitly selected profile. Each file must parse even if an override replaces
its values. Section validation runs on the merged result.

`${file:path}` references read their files with either option, and a relative
path still starts at the settings directory.
