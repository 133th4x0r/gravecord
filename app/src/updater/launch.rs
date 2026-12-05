//! Updating while the app starts, as the official host's splash does (bootstrap `splashScreen`, module 53006): before
//! the main window opens, an update is installed and the new version started instead (a host update ends in
//! `quitAndInstallUpdates`).
//!
//! A setup staged by an earlier session (the hourly check downloaded it and the title bar's button was never clicked)
//! is installed at once, before any window. The staged setup outlives the session as its file in the data folder's
//! `update` folder and a note beside it (`staged.json`). The note is only a hint: the file's path is rebuilt from the
//! version, and the file is checked again from disk against the release key ([`super::verify_signed`]) before it runs.
//!
//! Safety: nothing runs from a capture run, a debug build or a copy that is not an install; only the process holding
//! the single-instance claim may install; a version is tried at most once from a given version (`attempt.json`): when
//! the app starts again still at the old version, the update is left to the title bar's button.

use super::{
    Channel, Manifest, READY, Ready, State, Version, decode_hash, final_name, install_staged,
    is_offer, set_state, verify_file, verify_signed,
};
use anyhow::{Context, Result};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::Path;

/// The note a staged setup leaves beside it in the `update` folder.
pub(super) const STAGED_RECORD: &str = "staged.json";
/// The note of the last install started at launch.
pub(super) const ATTEMPT_RECORD: &str = "attempt.json";

/// Why this start does not update by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    Capture,
    DevelopmentBuild,
    /// The releases carry a Windows setup; an AppImage updates from the title bar's button.
    Unsupported,
    NotInstalled,
    /// Another copy holds the single-instance claim, or the claim could not be made.
    NoInstanceClaim,
}

impl Skip {
    fn reason(self) -> &'static str {
        match self {
            Self::Capture => "a capture run never updates",
            Self::DevelopmentBuild => "a debug build never updates",
            Self::Unsupported => "updates at launch install the Windows setup only",
            Self::NotInstalled => "this copy is not an install",
            Self::NoInstanceClaim => "this process does not hold the single-instance claim",
        }
    }
}

/// What decides whether a start may update at all.
#[derive(Clone, Copy, Debug)]
pub struct Gate {
    pub capture: bool,
    pub debug_build: bool,
    pub windows: bool,
    pub installed: bool,
    pub primary: bool,
}

/// The first reason this start may not update, in the order nothing is read before it is known.
pub fn gate(gate: &Gate) -> Result<(), Skip> {
    if gate.capture {
        return Err(Skip::Capture);
    }
    if gate.debug_build {
        return Err(Skip::DevelopmentBuild);
    }
    if !gate.windows {
        return Err(Skip::Unsupported);
    }
    if !gate.installed {
        return Err(Skip::NotInstalled);
    }
    if !gate.primary {
        return Err(Skip::NoInstanceClaim);
    }
    Ok(())
}

// ---- the notes ----

/// What [`STAGED_RECORD`] says: the staged setup's manifest from the feed and the channel it came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct StagedRecord {
    pub version: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub prerelease: bool,
    pub channel: String,
}

/// What [`ATTEMPT_RECORD`] says: the version an install was started for, and the version that started it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct AttemptRecord {
    pub version: String,
    pub from: String,
}

fn hex(hash: &[u8; 32]) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Writes through a temporary file, synced, and a rename: the note is whole or absent.
fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    use std::io::Write as _;
    let temp = path.with_extension("json.tmp");
    let written = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(&serde_json::to_vec(value)?)?;
        file.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written.with_context(|| format!("could not write {}", path.display()))
}

/// Leaves the note of a staged setup beside it. Called whenever a verified setup is staged.
pub(super) fn record_staged(dir: &Path, ready: &Ready, channel: Channel) {
    let record = StagedRecord {
        version: ready.manifest.version.to_string(),
        url: ready.manifest.url.to_string(),
        size: ready.manifest.size,
        sha256: hex(&ready.manifest.sha256),
        prerelease: ready.manifest.prerelease,
        channel: channel.key().to_owned(),
    };
    if let Err(error) = write_json(&dir.join(STAGED_RECORD), &record) {
        tracing::warn!(error = %format!("{error:#}"), "the staged update's note was not written");
    }
}

/// The staged setup a note describes, checked from disk: the file is the one the version names in `dir`, has the
/// note's size and SHA-256, and carries a manifest signed with `public_key` for that version and those bytes.
pub(super) fn verify_staged(
    dir: &Path,
    record: &StagedRecord,
    public_key: &[u8; 32],
) -> Result<Ready> {
    let version = Version::parse(&record.version)?;
    let path = dir.join(final_name(&version));
    let sha256 = decode_hash(&record.sha256)?;
    verify_file(&path, record.size, &sha256)?;
    verify_signed(&path, &version, public_key)?;
    let url = Url::parse(&record.url).context("the staged update's address is not a URL")?;
    Ok(Ready {
        manifest: Manifest {
            version,
            name: super::SETUP_ASSET.to_owned(),
            url,
            size: record.size,
            sha256,
            prerelease: record.prerelease,
            appimage: None,
        },
        path,
    })
}

/// Whether an install of `offered` was already started from `current`. Versions are compared for equality: after a
/// channel switch an offer may sort below the running version.
pub(super) fn attempted(
    attempt: Option<&AttemptRecord>,
    current: &Version,
    offered: &Version,
) -> bool {
    attempt.is_some_and(|attempt| {
        Version::parse(&attempt.version).is_ok_and(|version| &version == offered)
            && Version::parse(&attempt.from).is_ok_and(|from| &from == current)
    })
}

/// What to do with a staged setup at launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StagedPlan {
    Install,
    /// Leave it behind the title bar's button.
    Keep(&'static str),
    /// Delete it and its note.
    Discard(&'static str),
}

pub(super) fn plan_staged(
    current: &Version,
    channel: Channel,
    record: &StagedRecord,
    attempt: Option<&AttemptRecord>,
) -> StagedPlan {
    let Ok(version) = Version::parse(&record.version) else {
        return StagedPlan::Discard("its note names no version");
    };
    if record.channel != channel.key() {
        return StagedPlan::Discard("it belongs to the other channel");
    }
    if channel == Channel::Stable && record.prerelease {
        return StagedPlan::Discard("the stable channel takes releases only");
    }
    if !is_offer(current, &version, channel) {
        return StagedPlan::Discard("it is not newer than this version");
    }
    if attempted(attempt, current, &version) {
        return StagedPlan::Keep(
            "its install was started at an earlier launch and this is still the old version",
        );
    }
    StagedPlan::Install
}

// ---- the launch ----

/// Where a launch looks and what it runs. The app passes the data folder, the release key and the detached spawn;
/// the tests pass a scratch folder, a test key and a recorder.
pub(super) struct Env<'a> {
    pub dir: &'a Path,
    pub install_dir: &'a Path,
    pub public_key: &'a [u8; 32],
    pub current: &'a Version,
    pub channel: Channel,
    pub run: &'a dyn Fn(&Path, &[OsString]) -> std::io::Result<()>,
}

/// Records the attempt, then starts the setup (checked once more by [`super::apply_with`]).
pub(super) fn install(env: &Env<'_>, ready: &Ready) -> Result<()> {
    write_json(
        &env.dir.join(ATTEMPT_RECORD),
        &AttemptRecord {
            version: ready.manifest.version.to_string(),
            from: env.current.to_string(),
        },
    )?;
    tracing::info!(version = %ready.manifest.version, "launch update: starting the setup");
    super::apply_with(ready, env.install_dir, false, |path, args| {
        (env.run)(path, args)
    })
}

/// What the staged step did.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum StagedOutcome {
    /// The setup was started: the app quits and the setup starts the new version.
    Installed,
    /// The staged setup stays behind the button.
    Kept(Box<Ready>),
    /// Nothing staged, or nothing usable.
    Nothing,
}

/// The staged step: reads the notes, forgets an attempt the running version has moved past, and installs, keeps or
/// deletes the staged setup.
pub(super) fn staged_step(env: &Env<'_>) -> StagedOutcome {
    let attempt_path = env.dir.join(ATTEMPT_RECORD);
    let mut attempt: Option<AttemptRecord> = read_json(&attempt_path);
    if let Some(record) = &attempt
        && Version::parse(&record.from).ok().as_ref() != Some(env.current)
    {
        tracing::info!(
            attempted = %record.version,
            from = %record.from,
            "launch update: the last launch's install is behind this version"
        );
        let _ = std::fs::remove_file(&attempt_path);
        attempt = None;
    }
    let record_path = env.dir.join(STAGED_RECORD);
    let Some(record) = read_json::<StagedRecord>(&record_path) else {
        return StagedOutcome::Nothing;
    };
    let discard = |why: &str| {
        tracing::info!(version = %record.version, why, "launch update: the staged setup is deleted");
        if let Ok(version) = Version::parse(&record.version) {
            let _ = std::fs::remove_file(env.dir.join(final_name(&version)));
        }
        let _ = std::fs::remove_file(&record_path);
        StagedOutcome::Nothing
    };
    let plan = plan_staged(env.current, env.channel, &record, attempt.as_ref());
    if let StagedPlan::Discard(why) = plan {
        return discard(why);
    }
    let ready = match verify_staged(env.dir, &record, env.public_key) {
        Ok(ready) => {
            tracing::info!(version = %record.version, "launch update: the staged setup verified from disk");
            ready
        }
        Err(error) => {
            tracing::info!(error = %format!("{error:#}"), "launch update: the staged setup failed verification");
            return discard("it failed verification");
        }
    };
    match plan {
        StagedPlan::Install => match install(env, &ready) {
            Ok(()) => StagedOutcome::Installed,
            Err(error) => {
                tracing::info!(
                    error = %format!("{error:#}"),
                    "launch update: the staged setup did not start; it stays behind the title bar's button"
                );
                StagedOutcome::Kept(Box::new(ready))
            }
        },
        StagedPlan::Keep(why) => {
            tracing::info!(version = %record.version, why, "launch update: left to the title bar's button");
            StagedOutcome::Kept(Box::new(ready))
        }
        StagedPlan::Discard(_) => unreachable!("handled above"),
    }
}

/// What the start does after [`begin`].
pub enum Start {
    /// Open the main window.
    Normal,
    /// The staged setup was started: quit at once.
    Installed,
}

/// The start's update step. `primary` is whether this process holds the single-instance claim.
pub fn begin(primary: bool) -> Start {
    let exe = std::env::current_exe().ok();
    let install_dir = exe.as_deref().and_then(super::installed_dir);
    if let Err(skip) = gate(&Gate {
        capture: crate::storage::is_capture_run(),
        debug_build: cfg!(debug_assertions),
        windows: cfg!(windows),
        installed: install_dir.is_some(),
        primary,
    }) {
        tracing::info!(reason = skip.reason(), "launch update: skipped");
        return Start::Normal;
    }
    let (Some(install_dir), Some(data)) = (install_dir, crate::storage::data_dir()) else {
        tracing::info!(reason = "no data folder", "launch update: skipped");
        return Start::Normal;
    };
    let dir = data.join("update");
    let current = super::current_version();
    let channel = super::channel();
    let env = Env {
        dir: &dir,
        install_dir: &install_dir,
        public_key: &crate::release_key::PUBLIC_KEY,
        current: &current,
        channel,
        run: &super::spawn_detached,
    };
    match staged_step(&env) {
        StagedOutcome::Installed => Start::Installed,
        StagedOutcome::Kept(ready) => {
            stage_for_button(&dir, *ready, channel);
            Start::Normal
        }
        StagedOutcome::Nothing => Start::Normal,
    }
}

/// Puts a verified setup behind the title bar's button, as a finished download does.
fn stage_for_button(dir: &Path, ready: Ready, channel: Channel) {
    record_staged(dir, &ready, channel);
    let version = install_staged(&READY, dir, ready);
    set_state(State::Ready { version });
}

/// The note files of the `update` folder, which a sweep keeps.
pub(super) fn is_note(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == STAGED_RECORD || name == ATTEMPT_RECORD)
}

/// Forgets the staged note (a channel switch drops the staged setup).
pub(super) fn forget_staged(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(STAGED_RECORD));
}
