//! Prints the support a feed file gives a build: `support_check <feed.json> <pubkey file>
//! <identifier> <track> <version>`. The pubkey file holds `plugins.updater.pubkey`. Exits non-zero when the
//! minimum is `Unverified`. A `-dev` version is `Supported` without any check, so pass a release
//! version when verifying a feed.

#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command line program reports on the terminal"
)]

use std::process::ExitCode;

use fleet_updater::{Support, Track, support};
use semver::Version;

fn run(args: &[String]) -> Result<Support, String> {
    let [feed, pubkey, identifier, track, version] = args else {
        return Err(
            "usage: support_check <feed.json> <pubkey file> <identifier> <track> <version>".into(),
        );
    };
    let feed = std::fs::read_to_string(feed).map_err(|e| format!("cannot read {feed}: {e}"))?;
    let feed: serde_json::Value =
        serde_json::from_str(&feed).map_err(|e| format!("feed is not JSON: {e}"))?;
    let pubkey =
        std::fs::read_to_string(pubkey).map_err(|e| format!("cannot read {pubkey}: {e}"))?;
    let track = Track::parse(track).ok_or_else(|| format!("unknown track {track}"))?;
    let version = Version::parse(version).map_err(|e| format!("bad version {version}: {e}"))?;
    support(&feed, Some(pubkey.trim()), identifier, track, &version)
        .or_else(|reason| Ok(Support::Unverified(reason)))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(outcome) => {
            println!("{outcome:?}");
            if matches!(outcome, Support::Unverified(_)) {
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
