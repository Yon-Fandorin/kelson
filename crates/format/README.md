# kelson-format

Read and write JSON, TOML and YAML with Serde. Choose a format at run time
from a file extension, or use the YAML functions directly.

Add this dependency to `Cargo.toml`. You need Rust 1.101 or later.

```toml
[dependencies]
kelson-format = "0.1"
```

## Convert a document

`Format::from_path` checks the extension without opening the file. It ignores
ASCII case and accepts both `.yml` and `.yaml`.

```rust
use kelson_format::{
    Error, Format,
    serde::{Deserialize, Serialize},
    yaml,
};

#[derive(Deserialize, Serialize)]
#[serde(crate = "kelson_format::serde")]
struct Shop {
    name: String,
    max_orders: u32,
}

fn main() -> Result<(), Error> {
    let input = Format::from_path("shop.toml")?;
    let shop: Shop = input.decode("name = 'West'\nmax_orders = 10")?;
    let output = yaml::to_string(&shop)?;

    assert_eq!(yaml::from_str::<Shop>(&output)?.max_orders, 10);

    Ok(())
}
```

To read a file, use `let shop: Shop = Format::from_path(&path)?.decode(std::fs::read(&path)?)?;`
in a function that can return both I/O and format errors.

Use the application's struct when converting between formats. A TOML date
can turn into a map if you read it through `serde_json::Value`. TOML omits
map keys whose value is `None`. JSON writes infinity and NaN as `null`.
See [format limits](https://docs.rs/kelson-format/latest/kelson_format/#format-limits)
before saving a value in another format.

## YAML

`yaml::from_str` and `yaml::from_slice` can borrow from their input. They
follow the same rules as `Format::Yaml.decode`. Plain `yes` and `0755` stay
strings. Enum variants can be written as tags such as `!circle 2`, and most
other unknown tags are ignored. The reader rejects a second document with
content. An empty `---` on the last line is allowed.

Aliases can replay up to 100,000 parser events. The total size of scalar
values after expansion is limited to the input length plus 16 MiB. Set an
input size limit before you read untrusted YAML.

## Features

The `json`, `toml` and `yaml` features are on by default. To use just one,
disable the defaults and name the format you need.

```toml
[dependencies]
kelson-format = { version = "0.1", default-features = false, features = ["yaml"] }
```

## Documentation

- [API documentation](https://docs.rs/kelson-format)

## License

[MIT](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-MIT) OR [Apache-2.0](https://github.com/Yon-Fandorin/kelson/blob/main/LICENSE-APACHE)
