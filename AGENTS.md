# fleet-kit

Rust crates every app in the owner's fleet shares, one crate per system. Apps depend on a crate by git tag:
`fleet-updater = { git = "https://github.com/Medalink/fleet-kit", tag = "fleet-updater-v0.1.0" }`.

- Land every change with `ship` (roster `flows/fleet-kit.toml`). Open no pull request.
- `ship` runs `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`. The
  lint table in `Cargo.toml` is roster's `templates/rust/lints.toml`. Change it there first.
- A change an app needs gets a tag `<crate>-v<version>` after it lands, and the app moves to that tag in its own ship.

## Crates

- `fleet-updater`: stable and beta update tracks read from a signed `latest.json`, from Scarlet's updater.
