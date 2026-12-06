//! The update channel every Tauri app in the fleet shares: stable and beta tracks read from a
//! signed `latest.json`.
//!
//! The app registers `tauri-plugin-updater` unless [`is_active`] says its config turns the plugin
//! off, fills an [`UpdaterConfig`] with its own names and URLs, and calls [`check`]: the feed's
//! version and notes come back whatever they are, an update to install only when the feed is
//! newer. A build with the placeholder version `0.0.0-dev`, a plain `cargo build`, never offers an
//! installer unless the override base env var points the check at a test server. The app keeps to
//! itself where it stores the saved [`Track`] and how it installs the update it is offered.
//!
//! # Refused versions
//!
//! A feed may carry `min_supported` and `min_supported_signature`, a minisign signature of the
//! version text. [`check`] reads them into [`Found::support`], and both refusals are one typed
//! outcome the app turns into "Update required to sync and publish":
//!
//! ```no_run
//! use fleet_updater::Support;
//!
//! # fn show(found: fleet_updater::Found, website_status: u16) {
//! // 1. The feed says this build is below the signed minimum.
//! if let Support::UpdateRequired { min_supported } = &found.support {
//!     let _ = min_supported; // Some(version), show it
//! }
//! // 2. The website answered a request with 426 Upgrade Required.
//! if let Some(Support::UpdateRequired { .. }) = Support::from_status(website_status) {
//!     // same message; `min_supported` is None
//! }
//! // Anything else: `Support::Supported`, nothing to show.
//! # }
//! ```
//!
//! A minimum with a missing or wrong signature is an error from [`check`], never a refusal.

use std::time::Duration;

use semver::Version;
use tauri::{AppHandle, Config};
use tauri_plugin_updater::{Update, UpdaterExt};

/// Which feed an app reads: the newest release, or the fixed beta channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    /// The latest release's feed, `<feed_base>/latest/download/latest.json`.
    Release,
    /// The fixed beta-channel release's feed, replaced on every beta publish.
    Beta,
}

impl Track {
    /// The name the track goes by in settings and in override URLs.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Beta => "beta",
        }
    }

    /// The track whose name was saved; the inverse of [`Track::key`].
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "release" => Some(Self::Release),
            "beta" => Some(Self::Beta),
            _ => None,
        }
    }

    /// The track a saved choice names, or the one the build itself came from: a build with a
    /// `beta` prerelease follows the beta feed, anything else the release feed.
    #[must_use]
    pub fn resolve(saved: Option<&str>, version: &Version) -> Self {
        saved.and_then(Self::parse).unwrap_or_else(|| {
            if version.pre.as_str().starts_with("beta") {
                Self::Beta
            } else {
                Self::Release
            }
        })
    }
}

/// The app's version, from its package info.
#[must_use]
pub fn version(app: &AppHandle) -> Version {
    app.package_info().version.clone()
}

/// Whether the build is a placeholder `0.0.0-dev`, a plain `cargo build` nobody released.
#[must_use]
pub fn is_dev(v: &Version) -> bool {
    v.pre.as_str() == "dev"
}

/// The trimmed override base from the env var named `env_name`, trailing slash off: where the
/// feeds come from instead of the app's own URLs, e.g. a test server.
#[must_use]
pub fn override_base(env_name: &str) -> Option<String> {
    std::env::var(env_name)
        .ok()
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
}

/// Whether the app offers to install a newer build of itself: released builds only, unless an
/// override base points the check at a test server. Every build may still read the feed.
#[must_use]
pub fn enabled(v: &Version, env_name: &str) -> bool {
    !is_dev(v) || override_base(env_name).is_some()
}

/// Whether the app config turns the updater plugin on: `plugins.updater.active`, on when the
/// config does not say. `tauri-plugin-updater` has no switch of its own, so the app skips
/// registering the plugin when this is false, and then its webview `check()` fails before any
/// request is made.
#[must_use]
pub fn is_active(config: &Config) -> bool {
    config
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("active"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true)
}

/// The names and URLs an app gives the updater.
///
/// `feed_base` is the app's GitHub releases base, e.g.
/// `https://github.com/Medalink/scarlet-app/releases`: the release track reads
/// `<feed_base>/latest/download/latest.json`, the beta track
/// `<feed_base>/download/<beta_channel>/latest.json`. When the env var named `base_env` is set,
/// both tracks read `<base>/<track key>/latest.json` from it instead.
#[derive(Clone)]
pub struct UpdaterConfig {
    /// Name of the env var whose value overrides the feed base, e.g. `SCARLET_UPDATE_BASE`.
    pub base_env: &'static str,
    /// The app's release feed base.
    pub feed_base: String,
    /// Tag of the fixed release whose `latest.json` is the beta track's feed.
    pub beta_channel: String,
    /// Starts of release-note lines meant for whoever cuts the release, not for users.
    pub notes_drop_prefixes: &'static [&'static str],
}

impl UpdaterConfig {
    /// The URL of the track's `latest.json`, from the override base when the env var is set.
    pub fn feed_url(&self, track: Track) -> Result<tauri::Url, String> {
        let text = match override_base(self.base_env) {
            Some(base) => format!("{base}/{}/latest.json", track.key()),
            None => match track {
                Track::Release => format!("{}/latest/download/latest.json", self.feed_base),
                Track::Beta => {
                    format!(
                        "{}/download/{}/latest.json",
                        self.feed_base, self.beta_channel
                    )
                }
            },
        };
        text.parse()
            .map_err(|e| format!("Invalid update address ({text}): {e}"))
    }
}

/// Release notes without the lines for whoever cuts the release: lines starting with one of
/// `drop_prefixes`, plus repeated blank lines and the whitespace at the edges.
#[must_use]
pub fn clean_notes(body: &str, drop_prefixes: &[&str]) -> String {
    let mut out: Vec<&str> = Vec::new();
    for line in body.lines() {
        let line = line.trim_end();
        if drop_prefixes.iter().any(|p| line.starts_with(p)) {
            continue;
        }
        if line.is_empty() && out.last().is_none_or(|l| l.is_empty()) {
            continue;
        }
        out.push(line);
    }
    out.join("\n").trim().to_string()
}

/// The HTTP status a server answers to a client whose version it no longer supports.
pub const UPGRADE_REQUIRED: u16 = 426;

/// Whether the running build may still use the app's online features.
///
/// Below the feed's signed `min_supported` the app keeps working offline and shows
/// "Update required to sync and publish". The same outcome comes from a server that refuses the
/// build's requests with [`UPGRADE_REQUIRED`], see [`Support::from_status`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Support {
    /// The build is new enough, or the feed names no minimum, or the build is a dev build.
    Supported,
    /// The build is refused and must update before it syncs or publishes.
    UpdateRequired {
        /// The oldest version the server accepts; `None` when only a bare 426 said so.
        min_supported: Option<Version>,
    },
}

impl Support {
    /// The refusal a bare HTTP status stands for: [`UPGRADE_REQUIRED`] is `UpdateRequired`, any
    /// other status says nothing about support.
    #[must_use]
    pub fn from_status(status: u16) -> Option<Self> {
        (status == UPGRADE_REQUIRED).then_some(Self::UpdateRequired {
            min_supported: None,
        })
    }

    /// Whether the app must show its update-required message.
    #[must_use]
    pub fn is_refused(&self) -> bool {
        matches!(self, Self::UpdateRequired { .. })
    }
}

/// The `min_supported` a feed carries, or `Supported` when it carries none.
///
/// The feed's `min_supported` is a version string and its `min_supported_signature` a minisign
/// signature of those exact bytes, from the key the updater verifies installers with
/// (`plugins.updater.pubkey`, base64 as `tauri signer` writes it). A minimum with a missing or
/// wrong signature is an error, never a refusal, so a tampered feed cannot lock builds out. Dev
/// builds are always `Supported`.
pub fn support(
    raw_json: &serde_json::Value,
    pubkey: &str,
    current: &Version,
) -> Result<Support, String> {
    let Some(min) = raw_json
        .get("min_supported")
        .and_then(serde_json::Value::as_str)
    else {
        return Ok(Support::Supported);
    };
    let signature = raw_json
        .get("min_supported_signature")
        .and_then(serde_json::Value::as_str)
        .ok_or("The update feed's min_supported is not signed")?;
    verify_minimum(min, signature, pubkey)?;
    let min = Version::parse(min)
        .map_err(|e| format!("The update feed reported an invalid min_supported ({min}): {e}"))?;
    if is_dev(current) || *current >= min {
        return Ok(Support::Supported);
    }
    Ok(Support::UpdateRequired {
        min_supported: Some(min),
    })
}

fn verify_minimum(min: &str, signature: &str, pubkey: &str) -> Result<(), String> {
    use base64::Engine as _;
    let decode = |label: &str, text: &str| -> Result<String, String> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(text.trim())
            .map_err(|e| format!("The {label} is not base64: {e}"))?;
        String::from_utf8(bytes).map_err(|e| format!("The {label} is not text: {e}"))
    };
    let key = minisign_verify::PublicKey::decode(&decode("updater public key", pubkey)?)
        .map_err(|e| format!("The updater public key is invalid: {e}"))?;
    let signature =
        minisign_verify::Signature::decode(&decode("min_supported signature", signature)?)
            .map_err(|e| format!("The min_supported signature is invalid: {e}"))?;
    key.verify(min.as_bytes(), &signature, false)
        .map_err(|e| format!("The min_supported signature does not match: {e}"))
}

/// The updater public key from the app config, `plugins.updater.pubkey`.
#[must_use]
pub fn pubkey(config: &Config) -> Option<&str> {
    config.plugins.0.get("updater")?.get("pubkey")?.as_str()
}

/// What one check of a feed found.
pub struct Found {
    /// The update to install, only when the feed's version is newer than the app's and the app is
    /// [`enabled`].
    pub update: Option<Update>,
    /// The feed's version, whatever it is. `None` when nothing is published on the track yet,
    /// which is the case until the first release.
    pub version: Option<Version>,
    /// The feed's release notes, cleaned by [`clean_notes`].
    pub notes: String,
    /// The feed's release date.
    pub date: Option<String>,
    /// The feed's whole `latest.json`, for the entries only the app knows, such as an addon
    /// offer. `None` when nothing is published on the track yet.
    pub raw_json: Option<serde_json::Value>,
    /// Whether the running build is new enough for the feed's signed `min_supported`, see
    /// [`support`]. `Supported` when nothing is published on the track yet.
    pub support: Support,
}

/// Reads the track's feed through the updater plugin: the version and notes always, an update to
/// install only when it is newer. A feed with nothing published on it yet comes back `Ok` with no
/// version, not an error. The updater plugin must be registered on the app, which [`is_active`]
/// gates.
pub async fn check(
    app: &AppHandle,
    config: &UpdaterConfig,
    track: Track,
    current: &Version,
) -> Result<Found, String> {
    let updater = app
        .updater_builder()
        .endpoints(vec![config.feed_url(track)?])
        .map_err(|e| e.to_string())?
        .version_comparator(|_, _| true)
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let update = match updater.check().await {
        Ok(Some(u)) => u,
        Ok(None) | Err(tauri_plugin_updater::Error::ReleaseNotFound) => {
            return Ok(Found {
                update: None,
                version: None,
                notes: String::new(),
                date: None,
                raw_json: None,
                support: Support::Supported,
            });
        }
        Err(e) => return Err(format!("Could not check for updates: {e}")),
    };
    let version = Version::parse(&update.version).map_err(|e| {
        format!(
            "The update feed reported an invalid version ({}): {e}",
            update.version
        )
    })?;
    let notes = clean_notes(
        update.body.as_deref().unwrap_or(""),
        config.notes_drop_prefixes,
    );
    let date = update.date.map(|d| d.to_string());
    let raw_json = update.raw_json.clone();
    let support = match pubkey(app.config()) {
        Some(key) => support(&raw_json, key, current)?,
        None => Support::Supported,
    };
    Ok(Found {
        support,
        update: (version > *current && enabled(current, config.base_env)).then_some(update),
        version: Some(version),
        notes,
        date,
        raw_json: Some(raw_json),
    })
}
