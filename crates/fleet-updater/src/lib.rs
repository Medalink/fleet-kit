//! The update channel every Tauri app in the fleet shares: release and beta tracks read from a
//! signed `latest.json`.
//!
//! The app registers `tauri-plugin-updater` unless [`is_active`] says its config turns the plugin
//! off, fills an [`UpdaterConfig`] with its own names and URLs, and calls [`check`]: the feed's
//! version and notes come back whatever they are, an update to install only when the feed is
//! newer. A build with the placeholder version `0.0.0-dev`, a plain `cargo build`, never offers an
//! installer unless the override base env var points the check at a test server. The app keeps to
//! itself where it stores the saved [`Track`] and how it installs the update it is offered.
//!
//! # Feed contract
//!
//! `latest.json` is Tauri's static updater manifest (`version`, `notes`, `pub_date`, `platforms`)
//! plus two optional fields:
//!
//! | Field                    | Value                                                           |
//! | ------------------------ | --------------------------------------------------------------- |
//! | `min_supported`          | Semver text, a leading `v` allowed. Absent or `null`: no minimum. Any other type: malformed feed. |
//! | `min_supported_signature`| Base64 minisign signature, as `tauri signer sign` writes it, of the message below. |
//!
//! The signed message is exactly the UTF-8 bytes
//! `min_supported:<identifier>:<track>:<version>`, with no trailing newline. `<identifier>` is the
//! `identifier` of the app's Tauri config, `<track>` is [`Track::key`] (`release` or `beta`), and
//! `<version>` is the text of the `min_supported` field exactly as published. The key is the one
//! the updater verifies installers with, `plugins.updater.pubkey`. Binding the identifier and the
//! track keeps a signature made for another app or for the beta feed from replaying onto this
//! feed.
//!
//! [`Found::support`] is one of:
//!
//! | [`Support`]                | When                                                                 |
//! | -------------------------- | -------------------------------------------------------------------- |
//! | `Supported`                | A dev build, a feed with no minimum, or a build at or above a verified minimum. |
//! | `UpdateRequired`           | A verified minimum is above the build, or the server answered 426.   |
//! | `Unverified(reason)`       | The feed carries a minimum that cannot be trusted: no signature, a wrong one, no public key in the config, or a malformed field. The update offer is unaffected. |
//! | `Unknown`                  | No feed was read: nothing published on the track, a non-2xx answer, or 204. |
//!
//! Only `UpdateRequired` is a refusal. An app clears a refusal it holds only on `Supported`, so a
//! transient feed error or an unverifiable minimum never lifts it. Versions compare by semver
//! precedence, so build metadata (`1.2.3+abc`) never changes an outcome.
//!
//! The absence of a minimum cannot be signed, and the signed message carries no date. Whoever
//! controls the feed can therefore drop `min_supported`, or replay an older signed one for the
//! same app and track, and get `Supported`. The signature protects against a forged or misplaced
//! minimum, not against a feed that withholds one; a server that must refuse a build answers its
//! requests with 426 ([`Support::from_status`]) instead of relying on the feed alone.
//!
//! ```no_run
//! use fleet_updater::Support;
//!
//! # fn show(found: fleet_updater::Found, server_status: u16) {
//! match &found.support {
//!     Support::UpdateRequired { min_supported } => { let _ = min_supported; }
//!     Support::Unverified(reason) => { let _ = reason; }
//!     Support::Supported | Support::Unknown => {}
//! }
//! if Support::from_status(server_status).is_some_and(|s| s.is_refused()) {
//!     // the server refused the build with 426: same refusal, `min_supported` is None
//! }
//! # }
//! ```
//!
//! `cargo run -p fleet-updater --example support_check -- <feed.json> <pubkey file> <identifier>
//! <track> <version>` prints the outcome for a feed file, which is how a feed publisher checks a
//! signature before deploying it.

use std::time::Duration;

use semver::Version;
use tauri::{AppHandle, Config};
use tauri_plugin_updater::{Update, UpdaterExt};

/// Which feed an app reads: the newest release, or the fixed beta channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    /// The newest release's feed.
    Release,
    /// The beta channel's feed, replaced on every beta publish.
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

/// Where an app's feeds sit under its `feed_base`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FeedLayout {
    /// GitHub releases: the release track reads `<feed_base>/latest/download/latest.json`, the
    /// beta track `<feed_base>/download/<beta_channel>/latest.json`, where `beta_channel` is the
    /// tag of the fixed release whose `latest.json` is the beta feed.
    GithubReleases { beta_channel: String },
    /// A plain directory tree, e.g. an app's own website: each track reads
    /// `<feed_base>/<track key>/latest.json`.
    Directory,
}

/// The names and URLs an app gives the updater.
///
/// `feed_base` plus `layout` give each track's `latest.json`. When the env var named `base_env`
/// is set, both tracks read `<base>/<track key>/latest.json` from it instead, whatever the
/// layout.
#[derive(Clone)]
pub struct UpdaterConfig {
    /// Name of the env var whose value overrides the feed base, e.g. `APP_UPDATE_BASE`.
    pub base_env: &'static str,
    /// The app's feed base, e.g. `https://github.com/<owner>/<app>/releases`.
    pub feed_base: String,
    /// How the tracks' feeds sit under `feed_base`.
    pub layout: FeedLayout,
    /// Starts of release-note lines meant for whoever cuts the release, not for users.
    pub notes_drop_prefixes: &'static [&'static str],
}

impl UpdaterConfig {
    /// The URL of the track's `latest.json`, from the override base when the env var is set.
    pub fn feed_url(&self, track: Track) -> Result<tauri::Url, String> {
        let feed_base = self.feed_base.trim_end_matches('/');
        let text = match (override_base(self.base_env), &self.layout, track) {
            (Some(base), _, _) => format!("{base}/{}/latest.json", track.key()),
            (None, FeedLayout::Directory, _) => {
                format!("{feed_base}/{}/latest.json", track.key())
            }
            (None, FeedLayout::GithubReleases { .. }, Track::Release) => {
                format!("{feed_base}/latest/download/latest.json")
            }
            (None, FeedLayout::GithubReleases { beta_channel }, Track::Beta) => {
                format!("{feed_base}/download/{beta_channel}/latest.json")
            }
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

/// Whether the running build may still use the app's online features, see the feed contract in
/// the crate docs.
///
/// Below the feed's signed `min_supported` the app keeps working offline and blocks its online
/// features until it updates. The same refusal comes from a server that answers the build's
/// requests with [`UPGRADE_REQUIRED`], see [`Support::from_status`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Support {
    /// A dev build, a feed with no minimum, or a build at or above a verified minimum.
    Supported,
    /// The build is refused and must update before it uses the online features.
    UpdateRequired { min_supported: Option<Version> },
    /// The feed carries a `min_supported` that could not be trusted, with the reason. It refuses
    /// nothing and clears nothing; the update offer is unaffected.
    Unverified(String),
    /// No feed was read, so nothing is known about support.
    Unknown,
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

    /// Whether the app must block its online features and ask for an update.
    #[must_use]
    pub fn is_refused(&self) -> bool {
        matches!(self, Self::UpdateRequired { .. })
    }

    /// Whether the feed vouched for the build, the only outcome that may clear a refusal.
    #[must_use]
    pub fn is_supported(&self) -> bool {
        matches!(self, Self::Supported)
    }
}

/// The support a feed's `min_supported` gives `current` on `track`, per the feed contract in the
/// crate docs. `pubkey` is `plugins.updater.pubkey`, base64 as `tauri signer` writes it, and
/// `identifier` the app's Tauri config identifier.
///
/// Dev builds are `Supported` before anything is verified, and so is a feed whose `min_supported`
/// is absent or `null`.
///
/// # Errors
///
/// A `min_supported` of another type than string, one with no signature, one with no `pubkey` to
/// check it against, a signature that does not match, or a version that is not semver. None of
/// these may refuse a build.
pub fn support(
    raw_json: &serde_json::Value,
    pubkey: Option<&str>,
    identifier: &str,
    track: Track,
    current: &Version,
) -> Result<Support, String> {
    if is_dev(current) {
        return Ok(Support::Supported);
    }
    if !raw_json.is_object() {
        return Err("The update feed is not a JSON object".into());
    }
    let min = match raw_json.get("min_supported") {
        None | Some(serde_json::Value::Null) => return Ok(Support::Supported),
        Some(serde_json::Value::String(min)) => min,
        Some(other) => {
            let kind = match other {
                serde_json::Value::Bool(_) => "a boolean",
                serde_json::Value::Number(_) => "a number",
                serde_json::Value::Array(_) => "an array",
                _ => "an object",
            };
            return Err(format!(
                "The update feed's min_supported must be a string, not {kind}"
            ));
        }
    };
    let signature = raw_json
        .get("min_supported_signature")
        .and_then(serde_json::Value::as_str)
        .ok_or("The update feed's min_supported is not signed")?;
    let pubkey = pubkey.ok_or("The app config has no updater public key to check min_supported")?;
    let message = format!("min_supported:{identifier}:{}:{min}", track.key());
    verify_message(&message, signature, pubkey)?;
    let min_version = Version::parse(min.trim_start_matches('v'))
        .map_err(|e| format!("The update feed reported an invalid min_supported ({min}): {e}"))?;
    if current.cmp_precedence(&min_version).is_ge() {
        return Ok(Support::Supported);
    }
    Ok(Support::UpdateRequired {
        min_supported: Some(min_version),
    })
}

fn verify_message(message: &str, signature: &str, pubkey: &str) -> Result<(), String> {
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
    key.verify(message.as_bytes(), &signature, false)
        .map_err(|e| format!("The min_supported signature does not match: {e}"))
}

/// The updater public key from the app config, `plugins.updater.pubkey`.
#[must_use]
pub fn pubkey(config: &Config) -> Option<&str> {
    config.plugins.0.get("updater")?.get("pubkey")?.as_str()
}

/// What one check of a feed found.
pub struct Found {
    /// The update to install, only when the feed's version is newer than the app's by semver
    /// precedence and the app is [`enabled`].
    pub update: Option<Update>,
    /// The feed's version, whatever it is. `None` when no feed was read: nothing is published on the
    /// track yet (the case until the first release), the server answered 204 or a non-2xx status.
    pub version: Option<Version>,
    /// The feed's release notes, cleaned by [`clean_notes`].
    pub notes: String,
    /// The feed's release date.
    pub date: Option<String>,
    /// The feed's whole `latest.json`, for the entries only the app knows, such as an offer
    /// only the app understands. `None` when no feed was read.
    pub raw_json: Option<serde_json::Value>,
    /// What the feed says about the running build, see [`support`]. `Unknown` when no feed was
    /// read.
    pub support: Support,
}

impl Found {
    fn unpublished() -> Self {
        Self {
            update: None,
            version: None,
            notes: String::new(),
            date: None,
            raw_json: None,
            support: Support::Unknown,
        }
    }
}

/// Reads the track's feed through the updater plugin: the version and notes always, an update to
/// install only when it is newer. A feed with nothing published on it yet, or one that answers
/// with a non-2xx status, comes back `Ok` with no version and `Support::Unknown`, not an error. A
/// minimum that fails verification never fails the check: it comes back as
/// `Support::Unverified`. The updater plugin must be registered on the app, which [`is_active`]
/// gates.
///
/// # Errors
///
/// The feed address is invalid, the request fails, or the feed's `version` is not semver.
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
            return Ok(Found::unpublished());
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
    let support = support(
        &raw_json,
        pubkey(app.config()),
        &app.config().identifier,
        track,
        current,
    )
    .unwrap_or_else(Support::Unverified);
    Ok(Found {
        support,
        update: (version.cmp_precedence(current).is_gt() && enabled(current, config.base_env))
            .then_some(update),
        version: Some(version),
        notes,
        date,
        raw_json: Some(raw_json),
    })
}
