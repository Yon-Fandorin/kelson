# CLDR plural rules

`texts!` chooses plural categories, such as `one`, with the cardinal rules of
[Unicode CLDR](https://cldr.unicode.org) 48.2.

- `plurals.json` is `supplemental/plurals.json` of the npm package `cldr-core` 48.2.0, byte for
  byte. Do not edit it: `src/texts/cldr/read.rs` reads it as it is released.
- `LICENSE` is the license file of that package, the Unicode License v3 (`Unicode-3.0`), which the
  data is under. It has to stay beside the data.

## Updating to a new release

1. Download the package from `https://registry.npmjs.org/cldr-core/-/cldr-core-<version>.tgz` and
   replace `plurals.json` and `LICENSE` with `package/supplemental/plurals.json` and
   `package/LICENSE` from it.
2. Run `cargo test -p kelson-macros --features i18n` and `cargo test -p kelson-i18n`. The tests
   check every language of the file against the samples that CLDR lists beside each rule, and the
   rules of representative languages in a generated program. They fail on a rule in a form that
   `cldr/read.rs` does not read, and they hold the number of languages and samples of this release,
   which change with it.
3. `src/texts/plural.rs` lists the categories that Fluent chooses as the release does, and a test
   compares them with `fluent-bundle` in every language of the file. Where it fails, correct the
   lists there.
4. A language that the release no longer lists would choose `other` for every number, and a test
   fails if `src/texts/plural.rs` still names it. Where CLDR replaced its code, map the old code to
   the new one in `Rule::of` of `src/texts/cldr/read.rs`, and otherwise remove it from the lists. Do not
   only change the counts of step 2.
5. Change the version numbers in this file and in the documentation that names them.
