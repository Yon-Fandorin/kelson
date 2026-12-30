#!/bin/sh
set -eu

work=$(mktemp -d "${TMPDIR:-/var/tmp}/kelson-templates.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}/templates"
export CARGO_PROFILE_DEV_DEBUG=0
export RUSTFLAGS="${RUSTFLAGS:-} -D warnings"

for template in local-app service; do
    name="check-$template"
    project="$work/$name"
    cp -R "templates/$template" "$project"
    mv "$project/Cargo.toml.liquid" "$project/Cargo.toml"
    find "$project" -type f -exec sed -i.bak "s/{{project-name}}/$name/g" {} +
    find "$project" -name '*.bak' -delete
    if grep -rnF -e '{{' -e '{%' "$project"; then
        echo "The $template template still contains Liquid placeholders." >&2
        exit 1
    fi

    # Stable checkout paths let Cargo reuse builds across temporary projects.
    {
        printf '\n[patch.crates-io]\n'
        for manifest in crates/*/Cargo.toml; do
            package=$(awk -F '"' '/^name = / { print $2; exit }' "$manifest")
            printf '%s.path = "%s/%s"\n' "$package" "$PWD" "${manifest%/*}"
        done
    } >> "$project/Cargo.toml"

    # Cargo needs to add the generated package to the copy of the workspace lockfile.
    cp Cargo.lock "$project/Cargo.lock"
    cargo fmt --manifest-path "$project/Cargo.toml" --check
    cargo build --manifest-path "$project/Cargo.toml" --offline --quiet --all-targets
    cargo test --manifest-path "$project/Cargo.toml" --frozen --quiet --all-features
done
