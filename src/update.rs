//! Self-update from the project's GitHub releases.
//!
//! Each release publishes `update.json` (the version and the SHA-256 of every binary) and
//! `update.json.sig`, its Ed25519 signature. The agent trusts a release only if that
//! signature verifies against a key built into this binary, so a download that was
//! tampered with, or a release made without the signing key, is never installed.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
        Arc, Mutex, RwLock,
    },
    thread,
    time::{Duration, Instant},
};

use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{config_store::ConfigStore, paths, tray};

const RELEASES_URL: &str = "https://github.com/nubitio/nubit-hardware-agent/releases";
/// Points the updater at another server. For tests: releases still have to be signed.
const RELEASES_URL_ENV: &str = "NUBIT_HARDWARE_AGENT_RELEASES_URL";

/// Keys a release may be signed with. The private half lives in the release workflow's
/// `UPDATE_SIGNING_KEY` secret. To rotate: add the new key here, ship that release signed
/// with the old key, then sign with the new one and remove the old key later.
const TRUSTED_KEYS: &[[u8; 32]] = &[[
    0x07, 0x91, 0xdc, 0xa8, 0xb8, 0x9b, 0xc3, 0xd5, 0xe4, 0xa8, 0x16, 0xab, 0x3d, 0x9a, 0xae, 0x4c,
    0x03, 0xc1, 0x11, 0x2c, 0x40, 0x1c, 0xdc, 0x23, 0xc6, 0xb7, 0x20, 0xc2, 0xeb, 0x50, 0x59, 0xd4,
]];

const FIRST_CHECK_AFTER: Duration = Duration::from_secs(15);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// An update restarts the agent, so it waits for this long without print or weight requests.
const QUIET_BEFORE_RESTART: Duration = Duration::from_secs(10 * 60);
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_BINARY_BYTES: u64 = 128 * 1024 * 1024;

/// The `auto_update` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateMode {
    /// Download new versions and install them when the agent is not in use.
    Auto,
    /// Only tell the panel that there is a new version.
    Notify,
    /// Never contact the release server.
    Off,
}

impl UpdateMode {
    pub const IDS: [&'static str; 3] = ["auto", "notify", "off"];

    pub fn parse(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "notify" => Self::Notify,
            "off" => Self::Off,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateState {
    /// Nothing checked yet.
    Idle,
    Checking,
    UpToDate,
    /// A newer version exists and has not been downloaded.
    Available(String),
    Downloading(String),
    /// Downloaded and verified; installed once the agent is quiet.
    Ready(String),
    /// Installed; the agent is restarting into it.
    Restarting(String),
    /// A newer version exists but this copy cannot replace itself (no write access to its
    /// folder, or no build for this system): run the installer again.
    Manual(String),
    Failed(String),
}

/// Times the hardware was last used, so an update does not restart the agent mid-sale.
pub struct Activity {
    started: Instant,
    /// Milliseconds after `started` of the last print or weight request; 0 for none.
    last_ms: AtomicU64,
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            last_ms: AtomicU64::new(0),
        }
    }
}

impl Activity {
    pub fn touch(&self) {
        let ms = self.started.elapsed().as_millis() as u64;
        self.last_ms.store(ms.max(1), Ordering::Relaxed);
    }

    /// No request since the agent started, or none for `quiet`.
    fn is_quiet(&self, quiet: Duration) -> bool {
        match self.last_ms.load(Ordering::Relaxed) {
            0 => true,
            last => self.started.elapsed() >= Duration::from_millis(last) + quiet,
        }
    }
}

enum Command {
    CheckNow,
    InstallNow,
}

pub struct Updater {
    state: RwLock<UpdateState>,
    commands: Mutex<Sender<Command>>,
    pub activity: Activity,
}

impl Updater {
    /// Starts the background thread. `tray` receives the restart request after an install.
    pub fn start(config_store: Arc<ConfigStore>, tray: Arc<tray::TrayHandle>) -> Arc<Self> {
        let (tx, rx) = mpsc::channel();
        let updater = Arc::new(Self {
            state: RwLock::new(UpdateState::Idle),
            commands: Mutex::new(tx),
            activity: Activity::default(),
        });

        remove_leftovers();

        let worker = Arc::clone(&updater);
        thread::spawn(move || worker.run(&config_store, &tray, &rx));
        updater
    }

    pub fn state(&self) -> UpdateState {
        self.state.read().expect("update state lock").clone()
    }

    /// Looks for a new version now, whatever the mode.
    pub fn check_now(&self) {
        self.send(Command::CheckNow);
    }

    /// Downloads if needed and installs without waiting for the agent to be quiet.
    pub fn install_now(&self) {
        self.send(Command::InstallNow);
    }

    fn send(&self, command: Command) {
        if let Ok(tx) = self.commands.lock() {
            let _ = tx.send(command);
        }
    }

    fn set(&self, state: UpdateState) {
        *self.state.write().expect("update state lock") = state;
    }

    fn run(&self, config_store: &ConfigStore, tray: &tray::TrayHandle, rx: &Receiver<Command>) {
        let mut next_check = Instant::now() + FIRST_CHECK_AFTER;
        // The verified binary waiting to be installed, and its version.
        let mut ready: Option<(PathBuf, String)> = None;

        loop {
            let command = match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let mode = UpdateMode::parse(&config_store.get().auto_update);
            let install_now = matches!(command, Some(Command::InstallNow));
            let due = mode != UpdateMode::Off && Instant::now() >= next_check;

            if ready.is_none() && (command.is_some() || due) {
                next_check = Instant::now() + CHECK_EVERY;
                let download = install_now || mode == UpdateMode::Auto;
                match self.check(download) {
                    Ok(found) => ready = found,
                    Err(message) => {
                        tracing::warn!("Update check failed: {message}");
                        self.set(UpdateState::Failed(message));
                    }
                }
            }

            if let Some((binary, version)) = &ready {
                let quiet = self.activity.is_quiet(QUIET_BEFORE_RESTART);
                if install_now || (mode == UpdateMode::Auto && quiet) {
                    match install(binary) {
                        Ok(()) => {
                            tracing::info!("Installed version {version}; restarting");
                            self.set(UpdateState::Restarting(version.clone()));
                            tray.send(tray::AgentCommand::Restart);
                            return;
                        }
                        Err(err) => {
                            tracing::error!("Could not install version {version}: {err}");
                            self.set(UpdateState::Failed(format!(
                                "No se pudo instalar la versión {version}: {err}"
                            )));
                            ready = None;
                        }
                    }
                }
            }
        }
    }

    /// Looks at the latest release. Returns the downloaded binary when there is a newer
    /// version and `download` is set.
    fn check(&self, download: bool) -> Result<Option<(PathBuf, String)>, String> {
        self.set(UpdateState::Checking);
        let base = releases_url();
        let http = http_agent();

        let manifest_bytes = fetch(
            &http,
            &format!("{base}/latest/download/update.json"),
            MAX_MANIFEST_BYTES,
        )?;
        let signature = fetch(
            &http,
            &format!("{base}/latest/download/update.json.sig"),
            MAX_MANIFEST_BYTES,
        )?;
        if !signed_by_trusted_key(&manifest_bytes, &signature, TRUSTED_KEYS) {
            return Err("La firma de la actualización no es válida.".into());
        }
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
            .map_err(|err| format!("Manifiesto de actualización ilegible: {err}"))?;

        let current = env!("CARGO_PKG_VERSION");
        if !is_newer(&manifest.version, current) {
            self.set(UpdateState::UpToDate);
            return Ok(None);
        }
        let version = manifest.version.clone();
        tracing::info!("Version {version} is available (running {current})");

        let Some(asset) = platform_asset().and_then(|name| manifest.assets.get(name)) else {
            self.set(UpdateState::Manual(version));
            return Ok(None);
        };
        let target = pending_path();
        if !can_write_next_to_exe() {
            tracing::warn!(
                "Cannot write to {}: run the installer to update",
                paths::exe_path().display()
            );
            self.set(UpdateState::Manual(version));
            return Ok(None);
        }
        if !download {
            self.set(UpdateState::Available(version));
            return Ok(None);
        }

        self.set(UpdateState::Downloading(version.clone()));
        let url = format!("{base}/download/v{version}/{}", asset.file);
        let binary = fetch(&http, &url, MAX_BINARY_BYTES)?;
        if sha256_hex(&binary) != asset.sha256.to_ascii_lowercase() {
            return Err("La descarga no coincide con la versión publicada.".into());
        }
        write_executable(&target, &binary).map_err(|err| format!("No se pudo guardar: {err}"))?;
        if let Err(err) = reports_version(&target, &version) {
            let _ = std::fs::remove_file(&target);
            return Err(format!("La versión descargada no arranca: {err}"));
        }

        tracing::info!("Version {version} downloaded and verified");
        self.set(UpdateState::Ready(version.clone()));
        Ok(Some((target, version)))
    }
}

#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    /// Keyed by system, e.g. `windows-x86_64`.
    assets: HashMap<String, Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    file: String,
    sha256: String,
}

fn releases_url() -> String {
    std::env::var(RELEASES_URL_ENV)
        .ok()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| RELEASES_URL.to_owned())
        .trim_end_matches('/')
        .to_owned()
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(concat!("nubit-hardware-agent/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

fn fetch(http: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    // The panel shows the returned message; the address and the cause go to the log.
    let failed = |err: ureq::Error| {
        tracing::warn!("Download of {url} failed: {err}");
        "No se pudo conectar con el servidor de versiones. Revisa la conexión a internet."
            .to_owned()
    };
    let mut response = http.get(url).call().map_err(failed)?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(failed)
}

fn signed_by_trusted_key(message: &[u8], signature: &[u8], keys: &[[u8; 32]]) -> bool {
    let Ok(signature) = Signature::from_slice(signature) else {
        return false;
    };
    keys.iter().any(|key| {
        VerifyingKey::from_bytes(key)
            .is_ok_and(|key| key.verify_strict(message, &signature).is_ok())
    })
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `major.minor.patch`, and whether a pre-release suffix follows.
fn parse_version(version: &str) -> Option<([u64; 3], bool)> {
    let version = version.trim().trim_start_matches('v');
    let (numbers, pre) = match version.split_once('-') {
        Some((numbers, _)) => (numbers, true),
        None => (version, false),
    };
    let mut parts = numbers.split('.').map(|part| part.parse::<u64>().ok());
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some((numbers, pre))
}

/// Whether `candidate` should replace `current`. Pre-releases are never installed; a
/// release replaces a pre-release of the same number.
fn is_newer(candidate: &str, current: &str) -> bool {
    let (Some((candidate, candidate_pre)), Some((current, current_pre))) =
        (parse_version(candidate), parse_version(current))
    else {
        return false;
    };
    !candidate_pre && (candidate > current || (candidate == current && current_pre))
}

/// The key of this system's binary in the manifest.
fn platform_asset() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("windows-x86_64"),
        ("linux", "x86_64") => Some("linux-x86_64"),
        ("macos", "x86_64") => Some("macos-x86_64"),
        ("macos", "aarch64") => Some("macos-arm64"),
        _ => None,
    }
}

fn sibling(suffix: &str) -> PathBuf {
    let mut path = paths::exe_path().as_os_str().to_owned();
    path.push(suffix);
    PathBuf::from(path)
}

/// Where a downloaded version waits to be installed.
fn pending_path() -> PathBuf {
    sibling(".new")
}

/// The version that was running before the last update.
fn previous_path() -> PathBuf {
    sibling(".old")
}

fn remove_leftovers() {
    // On Windows the previous version may still be closing; it goes on the next start.
    let _ = std::fs::remove_file(previous_path());
    let _ = std::fs::remove_file(pending_path());
}

fn can_write_next_to_exe() -> bool {
    let probe = sibling(".write-test");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

fn write_executable(path: &Path, binary: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, binary)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// Runs the downloaded binary with `--version`: a build that cannot start on this machine
/// must not replace one that works.
fn reports_version(binary: &Path, version: &str) -> Result<(), String> {
    let output = std::process::Command::new(binary)
        .arg("--version")
        .output()
        .map_err(|err| err.to_string())?;
    let printed = String::from_utf8_lossy(&output.stdout);
    if output.status.success() && printed.trim() == version_line(version) {
        Ok(())
    } else {
        Err(format!("respondió \"{}\"", printed.trim()))
    }
}

/// What `--version` prints.
pub fn version_line(version: &str) -> String {
    format!("{} {version}", paths::APP_NAME)
}

/// Puts the downloaded binary in place of the running one. A running executable can be
/// renamed on every supported system, so the old one is moved aside, not overwritten.
fn install(binary: &Path) -> std::io::Result<()> {
    let exe = paths::exe_path();
    let previous = previous_path();
    let _ = std::fs::remove_file(&previous);
    std::fs::rename(exe, &previous)?;
    if let Err(err) = std::fs::rename(binary, exe) {
        // Put the working version back.
        let _ = std::fs::rename(&previous, exe);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn only_newer_releases_are_installed() {
        assert!(is_newer("0.6.1", "0.6.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(is_newer("0.6.0", "0.6.0-rc.1"));

        assert!(!is_newer("0.6.0", "0.6.0"));
        assert!(!is_newer("0.5.9", "0.6.0"));
        assert!(!is_newer("0.7.0-rc.1", "0.6.0"));
        assert!(!is_newer("0.6.0-rc.2", "0.6.0-rc.1"));
        assert!(!is_newer("latest", "0.6.0"));
        assert!(!is_newer("0.6", "0.5.0"));
        assert!(!is_newer("0.6.1.2", "0.6.0"));
    }

    #[test]
    fn a_manifest_must_be_signed_by_a_trusted_key() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let trusted = [key.verifying_key().to_bytes()];
        let manifest = br#"{"version":"0.6.1","assets":{}}"#;
        let signature = key.sign(manifest).to_bytes();

        assert!(signed_by_trusted_key(manifest, &signature, &trusted));

        let tampered = br#"{"version":"9.9.9","assets":{}}"#;
        assert!(!signed_by_trusted_key(tampered, &signature, &trusted));

        let other = SigningKey::from_bytes(&[8; 32]).sign(manifest).to_bytes();
        assert!(!signed_by_trusted_key(manifest, &other, &trusted));
        assert!(!signed_by_trusted_key(manifest, b"short", &trusted));
        assert!(!signed_by_trusted_key(manifest, &signature, &[]));
        // Not signed with the key built into the agent.
        assert!(!signed_by_trusted_key(manifest, &signature, TRUSTED_KEYS));
    }

    #[test]
    fn manifest_and_hash_formats() {
        let manifest: Manifest = serde_json::from_str(
            r#"{ "version": "0.6.1",
                 "assets": { "windows-x86_64": { "file": "a.exe", "sha256": "ABC" } } }"#,
        )
        .unwrap();
        assert_eq!(manifest.version, "0.6.1");
        assert_eq!(manifest.assets["windows-x86_64"].file, "a.exe");
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn updates_wait_for_a_quiet_agent() {
        let activity = Activity::default();
        assert!(activity.is_quiet(Duration::from_secs(600)));
        activity.touch();
        assert!(!activity.is_quiet(Duration::from_secs(600)));
        thread::sleep(Duration::from_millis(5));
        assert!(activity.is_quiet(Duration::from_millis(1)));
    }

    #[test]
    fn update_mode_ids() {
        assert_eq!(UpdateMode::parse("Notify"), UpdateMode::Notify);
        assert_eq!(UpdateMode::parse("off"), UpdateMode::Off);
        assert_eq!(UpdateMode::parse("auto"), UpdateMode::Auto);
    }
}
