# fleet-kit

Rust crates every app in the owner's fleet shares, one crate per system. Apps depend on a crate by git tag:
`fleet-updater = { git = "https://github.com/Medalink/fleet-kit", tag = "fleet-updater-v0.4.0" }`.

- Land every change with `ship` (roster `flows/fleet-kit.toml`). Open no pull request.
- `ship` runs `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`. The
  lint table in `Cargo.toml` is roster's `templates/rust/lints.toml`. Change it there first.
- A change an app needs gets a tag `<crate>-v<version>` after it lands, and the app moves to that tag in its own ship.

## Crates

- `fleet-media`: dependency-free JPEG, PNG and WebP header inspection, pixel budgets and thumbnail geometry. Callers own decode limits, orientation, filters, codecs and storage.
- `fleet-updater`: release and beta update tracks read from a signed `latest.json`, from Scarlet's updater.

## fleet-updater

The app depends on the crate by tag, keeps its own saved track and install path, and registers the plugin unless the config turns it off:

```toml
[dependencies]
fleet-updater = { git = "https://github.com/Medalink/fleet-kit", tag = "fleet-updater-v0.4.0" }
```

```rust
let config = fleet_updater::UpdaterConfig {
    base_env: "SCARLET_UPDATE_BASE",
    feed_base: "https://github.com/Medalink/scarlet-app/releases".into(),
    layout: fleet_updater::FeedLayout::GithubReleases { beta_channel: "beta-channel".into() },
    notes_drop_prefixes: &["Install:", "App commit:", "Beta of "],
};

// in the Tauri builder, when the app config wants the plugin:
.plugin(tauri_plugin_updater::Builder::new().build())

// a check: feed version and notes always, an installer only when newer
let version = fleet_updater::version(&app);
let track = fleet_updater::Track::resolve(saved_track.as_deref(), &version);
let found = fleet_updater::check(&app, &config, track, &version).await?;
if let Some(update) = found.update {
    update.download_and_install(on_chunk, on_finish).await?;
}
```

An app that serves its feeds from its own site, `<feed_base>/<track>/latest.json`, sets `layout: fleet_updater::FeedLayout::Directory`. `found.support` carries the signed `min_supported` outcome (feed contract and signed message in the crate docs); an app clears a refusal only on `Support::Supported`.

`plugins.updater.active: false` in the app config keeps the plugin unregistered (`fleet_updater::is_active`); test and perf builds set it so they never reach the feed. The feed's pubkey and minisign signature check stay in the app's `tauri.conf.json`; the crate reads the pubkey and identifier from it to verify the signed `min_supported`.
