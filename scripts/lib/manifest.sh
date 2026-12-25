# shellcheck shell=bash
# Prints a string value from a root Cargo.toml read on stdin, such as
# `manifest_value rust-version < Cargo.toml`. Spacing around "=" may vary.
manifest_value() {
  sed -n "s/^$1[[:space:]]*=[[:space:]]*\"\([^\"]*\)\".*/\1/p"
}
