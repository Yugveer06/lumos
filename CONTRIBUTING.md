# Contributing

For anything bigger than a small fix, open an issue first, so that we agree on it before you write code.

## Checks

`rust-toolchain.toml` picks the Rust version. Run these before you push:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

## Pull requests

- Branch from `main` and keep to one change.
- A bug fix needs a test that fails without it.
- End the description with notes for users, which a check requires:

  ```text
  Release Notes:

  - Fixed the clipboard list losing its place after pinning an entry.
  ```

  Write one bullet for each change they would notice, or `- N/A`. Start it with `Breaking:` when
  something they rely on stops working.
- Pull requests are squashed, and the title and description become the commit message.
- Leave `CHANGELOG.md` and the version alone. They change with a release.

By contributing you agree that your work is licensed under [GPL-3.0-or-later](LICENSE).
