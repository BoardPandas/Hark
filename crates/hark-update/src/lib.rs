//! In-app update checking and self-update against GitHub Releases.
//!
//! Windows installs signed Setup packages; macOS replaces a verified, notarized
//! application bundle. A Linux build is installed by
//! `apt`/`dnf`/`pacman` from the `.deb`/`.rpm`/`.pkg.tar.zst` this repo
//! publishes, and those files belong to the package manager: overwriting one in
//! place would fail its integrity checks and be silently reverted by the next
//! `upgrade`. So on Linux this crate does step 1 and stops — `hark-app`'s
//! updater reports the new version and offers the release page, and the package
//! manager does the installing.
//!
//! On Windows, where Hark ships as `Hark-<version>-windows-x64-setup.exe`:
//!
//! 1. `check` — asks the Releases API for the latest tag and compares it, by
//!    SemVer, to the running version.
//! 2. `download` — streams the signed installer next to the running exe.
//! 3. [`verify_release`] — check the Windows signature and publisher with
//!    [`verify`], then verify the detached ML-DSA-87 signature.
//! 4. `install` — start the installer silently and exit, letting Setup close
//!    this process, replace the files and start Hark again.
//!
//! Running Inno Setup keeps the uninstall record, shortcuts and autostart
//! entry consistent. Replacing the exe alone leaves Add/Remove Programs
//! showing the version that first installed Hark.
//!
//! Everything here is blocking; callers run it on a worker thread and pass the
//! process-wide `reqwest::blocking::Client` (keep-alive + TLS resumption). No
//! API key or audio ever passes through this crate, so nothing here logs
//! secrets.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

#[cfg(target_os = "macos")]
mod macos;

#[cfg(any(windows, test))]
mod cleanup;
#[cfg(windows)]
pub use cleanup::clean_installer;

mod pq;
mod verify;
pub use pq::{download_signature, signature_asset_name, verify_pq, verify_pq_with_keys};
pub use verify::verify;

/// Verify a downloaded update with BOTH gates: OS native code signing
/// (Windows Authenticode + signer-subject match, or macOS Developer ID +
/// notarization) AND Hark's post-quantum FIPS 204 ML-DSA-87 detached signature.
pub fn verify_release(
    staged: &Path,
    asset_name: &str,
    signature_text: Option<&str>,
) -> Result<(), UpdateError> {
    verify(staged)?;
    verify_pq(staged, asset_name, signature_text)
}

/// GitHub repository that publishes Hark releases.
const REPO_OWNER: &str = "BoardPandas";
const REPO_NAME: &str = "Hark";

/// GitHub requires a User-Agent on every API request or it returns 403.
const USER_AGENT: &str = concat!(
    "hark-update/",
    env!("CARGO_PKG_VERSION"),
    " (BoardPandas/Hark)"
);

/// The published asset is named `Hark-<version>-windows-x64-setup.exe`; match
/// by suffix so a version change in the middle does not break the picker. The
/// Linux assets on the same release are deliberately NOT matched here: see
/// the module docs on why nothing self-installs over a packaged file.
const WINDOWS_ASSET_SUFFIX: &str = "-windows-x64-setup.exe";

/// Parameters passed to the downloaded installer by [`install`]. `relaunch=yes`
/// is Hark's own, read by `installer/hark.iss`; the rest are Inno Setup's.
/// Pinned against the installer script by a test below, because a rename on
/// either side would leave the app silently not restarting after an update.
#[cfg(any(not(target_os = "macos"), test))]
const INSTALLER_RELAUNCH_ARG: &str = "/relaunch=yes";
#[cfg(not(target_os = "macos"))]
const INSTALLER_ARGS: &[&str] = &[
    "/SILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    INSTALLER_RELAUNCH_ARG,
];

/// Inno Setup and the macOS install helper pass this flag when restarting
/// Hark so the new process waits for the outgoing instance to release its
/// single-instance lock.
pub const RELAUNCHED_FLAG: &str = "--relaunched-after-update";

/// A binary download can take much longer than the STT client's 15 s total
/// timeout, so the download request overrides it with a generous ceiling.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not parse version {value:?}: {source}")]
    Version {
        value: String,
        source: semver::Error,
    },
    #[error("the latest release has no download for this platform")]
    NoPlatformAsset,
    /// The release carries no Windows exe asset (cannot self-install).
    #[error("the latest release has no Windows download")]
    NoWindowsAsset,
    /// Signature verification refused the downloaded file.
    #[error("update verification failed: {0}")]
    Verification(String),
    /// Could not locate the running executable to stage next to / relaunch.
    #[error("cannot locate the running executable: {0}")]
    CurrentExe(String),
}

/// A newer release than the one running.
#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    /// Normalized SemVer string, e.g. `0.14.0`.
    pub version: String,
    /// The git tag, e.g. `v0.14.0`.
    pub tag: String,
    /// Release notes body (may be empty).
    pub notes: String,
    /// The release page on github.com, used when native install is unavailable.
    pub html_url: String,
    /// The current platform asset filename, empty if the release has none.
    pub asset_name: String,
    /// Direct download URL for the current platform asset, empty if none.
    pub asset_url: String,
    /// Detached ML-DSA-87 signature filename (`<asset>.mldsa87.sig`), empty if absent.
    pub signature_name: String,
    /// Direct download URL for the detached ML-DSA-87 signature, empty if absent.
    pub signature_url: String,
}

impl ReleaseInfo {
    /// True when a Windows asset exists to self-install; false means the UI
    /// should fall back to opening [`ReleaseInfo::html_url`].
    pub fn has_windows_asset(&self) -> bool {
        self.asset_name.ends_with(WINDOWS_ASSET_SUFFIX) && !self.asset_url.is_empty()
    }

    /// Whether this release includes the native installer for this machine.
    pub fn has_installable_asset(&self) -> bool {
        !self.asset_url.is_empty()
            && platform_asset_suffix().is_some_and(|suffix| self.asset_name.ends_with(suffix))
    }
}

// --- GitHub Releases API JSON (only the fields we use) ---

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// Ask GitHub for the latest release and compare it to `current_version`
/// (typically `env!("CARGO_PKG_VERSION")`). Returns `Ok(Some(_))` only when the
/// release is strictly newer, `Ok(None)` when already up to date.
///
/// `releases/latest` excludes drafts and prereleases, so only real releases are
/// ever offered.
pub fn check(
    client: &reqwest::blocking::Client,
    current_version: &str,
) -> Result<Option<ReleaseInfo>, UpdateError> {
    let current = parse_version(current_version)?;
    let url = format!("https://api.github.com/repos/{REPO_OWNER}/{REPO_NAME}/releases/latest");

    let release: GhRelease = client
        .get(&url)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()?
        .error_for_status()?
        .json()?;

    let latest = parse_version(release.tag_name.trim_start_matches('v'))?;
    if latest <= current {
        log::info!("update check: running {current} is current (latest {latest})");
        return Ok(None);
    }

    let asset = release
        .assets
        .iter()
        .find(|a| platform_asset_suffix().is_some_and(|suffix| a.name.ends_with(suffix)));
    let sig_asset = asset.and_then(|a| {
        let wanted = signature_asset_name(&a.name);
        release.assets.iter().find(|s| s.name == wanted)
    });
    log::info!(
        "update check: {latest} available (running {current}); platform asset: {}, pq sig: {}",
        asset.is_some(),
        sig_asset.is_some(),
    );

    Ok(Some(ReleaseInfo {
        version: latest.to_string(),
        tag: release.tag_name,
        notes: release.body.unwrap_or_default(),
        html_url: release.html_url,
        asset_name: asset.map(|a| a.name.clone()).unwrap_or_default(),
        asset_url: asset
            .map(|a| a.browser_download_url.clone())
            .unwrap_or_default(),
        signature_name: sig_asset.map(|s| s.name.clone()).unwrap_or_default(),
        signature_url: sig_asset
            .map(|s| s.browser_download_url.clone())
            .unwrap_or_default(),
    }))
}

/// Download the platform installer. Windows stages next to the executable;
/// macOS uses an exclusive temporary DMG outside the signed bundle. Returns
/// the staged path, which the caller removes after installation or failure.
pub fn download(
    client: &reqwest::blocking::Client,
    release: &ReleaseInfo,
) -> Result<PathBuf, UpdateError> {
    if !release.has_installable_asset() {
        return Err(UpdateError::NoPlatformAsset);
    }
    let bytes = client
        .get(&release.asset_url)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .timeout(DOWNLOAD_TIMEOUT)
        .send()?
        .error_for_status()?
        .bytes()?;

    // On macOS staged_path allocates an exclusive tempfile. Create it only
    // after the request succeeds, and remove partial data on a disk error.
    let staged = staged_path(&release.asset_name)?;
    if let Err(error) = std::fs::write(&staged, &bytes) {
        if let Err(cleanup) = std::fs::remove_file(&staged) {
            log::warn!("could not remove incomplete update download: {cleanup}");
        }
        return Err(error.into());
    }
    log::info!(
        "staged update: {} ({} bytes)",
        staged.display(),
        bytes.len()
    );
    Ok(staged)
}

/// Start the (already verified) installer and return so the caller can exit.
/// Call [`verify_release`] first.
///
/// **The caller MUST exit promptly.** The installer replaces `Hark.exe`, and
/// Windows will not overwrite a running image: `hark.iss` sets
/// `CloseApplications=yes`, so Setup asks the Restart Manager to close this
/// process. Lingering turns a silent update into a stall.
///
/// The flags, and why each one:
///   /SILENT             no wizard, but still a progress window, so a user who
///                       clicked "Download & install" sees that something is
///                       happening. /VERYSILENT would look like nothing did.
///   /SUPPRESSMSGBOXES   an unattended run must never block on a dialog.
///   /NORESTART          Hark is per-user and needs no reboot; Setup must not
///                       ask for one.
///   {RELAUNCH_ARG}      our own parameter, read by hark.iss's `[Run]` check.
///                       `[Run]`'s interactive entry is `skipifsilent`, so
///                       without this nothing would start Hark again and the
///                       update would end with the app simply gone.
#[cfg(not(target_os = "macos"))]
pub fn install(staged: &Path) -> Result<(), UpdateError> {
    spawn_detached(staged, INSTALLER_ARGS)?;
    log::info!("installer started: {}", staged.display());
    Ok(())
}

/// Prepare on the update worker. Launch Setup only after the outgoing
/// process has flushed its data, so Restart Manager cannot interrupt it.
#[cfg(not(target_os = "macos"))]
pub fn prepare_install(
    staged: &Path,
) -> Result<impl FnOnce() -> Result<(), UpdateError> + Send + 'static, UpdateError> {
    let staged = staged.to_owned();
    std::fs::File::open(&staged)?;
    Ok(move || install(&staged))
}

#[cfg(not(target_os = "macos"))]
fn staged_path(asset_name: &str) -> Result<PathBuf, UpdateError> {
    let exe = current_exe()?;
    let dir = exe
        .parent()
        .ok_or_else(|| UpdateError::CurrentExe("running exe has no parent directory".into()))?;
    Ok(dir.join(format!("{asset_name}.download")))
}

fn current_exe() -> Result<PathBuf, UpdateError> {
    std::env::current_exe().map_err(|e| UpdateError::CurrentExe(e.to_string()))
}

#[cfg(target_os = "macos")]
use macos::staged_path;
#[cfg(target_os = "macos")]
pub use macos::{install, prepare_install};

/// Whether the installed app can update itself. The first call checks signing
/// and write access on macOS; subsequent calls read the cached result.
pub fn self_install_supported() -> bool {
    #[cfg(target_os = "macos")]
    {
        static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        cfg!(target_arch = "aarch64") && *SUPPORTED.get_or_init(macos::self_install_supported)
    }
    #[cfg(not(target_os = "macos"))]
    {
        cfg!(windows)
    }
}

fn platform_asset_suffix() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        cfg!(target_arch = "aarch64").then_some("-macos-arm64.dmg")
    } else {
        Some(WINDOWS_ASSET_SUFFIX)
    }
}

fn parse_version(value: &str) -> Result<semver::Version, UpdateError> {
    semver::Version::parse(value.trim()).map_err(|source| UpdateError::Version {
        value: value.to_string(),
        source,
    })
}

#[cfg(windows)]
fn spawn_detached(exe: &Path, args: &[&str]) -> Result<(), UpdateError> {
    use std::os::windows::process::CommandExt;
    // CREATE_NO_WINDOW: no console window for the child (LL-G Rust HIGH #2).
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(exe)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    Ok(())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn spawn_detached(exe: &Path, args: &[&str]) -> Result<(), UpdateError> {
    std::process::Command::new(exe).args(args).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> ReleaseInfo {
        ReleaseInfo {
            version: "9.9.9".into(),
            tag: "v9.9.9".into(),
            notes: String::new(),
            html_url: String::new(),
            asset_name: "Hark-9.9.9-windows-x64-setup.exe".into(),
            asset_url: "https://example.invalid/a.exe".into(),
            signature_name: "Hark-9.9.9-windows-x64-setup.exe.mldsa87.sig".into(),
            signature_url: "https://example.invalid/a.exe.mldsa87.sig".into(),
        }
    }

    /// The installer script and this crate have to agree on three strings, and
    /// nothing at compile time makes them: one is Rust, the other is Pascal in
    /// a `.iss`. Every disagreement fails the same silent way — the update
    /// installs, Setup closes Hark, and nothing starts it again, leaving the
    /// user with no running app and no error. So pin them here.
    ///
    /// Same reasoning as the `Hark`-prefixed device-name match between
    /// hark-inject and hark-hotkey: two ends keyed off one string, each with a
    /// test holding it still.
    fn installer_script() -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../installer/hark.iss")
            .canonicalize()
            .expect("installer/hark.iss is part of this repo");
        std::fs::read_to_string(path).expect("installer/hark.iss is readable")
    }

    #[test]
    fn installer_reads_the_relaunch_parameter_we_pass() {
        let iss = installer_script();
        // `/relaunch=yes` on our side; `{param:relaunch|no}` on the script's.
        let name = INSTALLER_RELAUNCH_ARG
            .trim_start_matches('/')
            .split('=')
            .next()
            .expect("the arg is /name=value");
        assert!(
            iss.contains(&format!("{{param:{name}|")),
            "hark.iss does not read a `{name}` parameter, but `install` passes \
             {INSTALLER_RELAUNCH_ARG}; an update would end with Hark closed and \
             nothing restarting it"
        );
    }

    #[test]
    fn installer_relaunches_with_the_flag_main_understands() {
        let iss = installer_script();
        assert!(
            iss.contains(RELAUNCHED_FLAG),
            "hark.iss must relaunch Hark with {RELAUNCHED_FLAG} so the new \
             process waits out the single-instance lock instead of exiting"
        );
    }

    #[test]
    fn installer_output_name_matches_the_asset_we_look_for() {
        let iss = installer_script();
        // OutputBaseFilename has no extension; the published asset adds .exe.
        let base = WINDOWS_ASSET_SUFFIX
            .strip_suffix(".exe")
            .expect("the asset is an .exe");
        assert!(
            iss.contains(&format!("OutputBaseFilename=Hark-{{#AppVersion}}{base}")),
            "hark.iss builds a different filename than {WINDOWS_ASSET_SUFFIX}, \
             so the updater would find no asset on a release"
        );
    }

    #[test]
    fn parse_of_latest_release_fixture() {
        // A trimmed real-shape releases/latest payload. Normal escaped string
        // (not raw): the release body starts with `### `, whose leading `"#`
        // would otherwise close an r#"..."# literal early.
        let json = "{\
            \"tag_name\": \"v0.14.0\",\
            \"body\": \"### Added\\n- Update checker\",\
            \"html_url\": \"https://github.com/BoardPandas/Hark/releases/tag/v0.14.0\",\
            \"assets\": [\
                {\"name\": \"Hark-0.14.0-windows-x64.exe\",\
                 \"browser_download_url\": \"https://example.invalid/win\"}\
            ]\
        }";
        let release: GhRelease = serde_json::from_str(json).unwrap();
        assert_eq!(release.tag_name, "v0.14.0");
        assert_eq!(release.assets.len(), 1);
        let latest = parse_version(release.tag_name.trim_start_matches('v')).unwrap();
        assert_eq!(latest.to_string(), "0.14.0");
    }

    #[test]
    fn platform_picker_rejects_other_architectures() {
        let mut release = info();
        if let Some(suffix) = platform_asset_suffix() {
            release.asset_name = format!("Hark-9.9.9{suffix}");
            assert!(release.has_installable_asset());
        } else {
            release.asset_name = "Hark-9.9.9-macos-arm64.dmg".into();
            assert!(!release.has_installable_asset());
        }
        release.asset_name = "Hark-9.9.9-linux-x64.deb".into();
        assert!(!release.has_installable_asset());
        release.asset_name = "Hark-9.9.9-windows-x64.exe".into();
        assert!(!release.has_installable_asset());
        release.asset_name.clear();
        assert!(!release.has_installable_asset());
        if cfg!(target_os = "macos") {
            release.asset_name = "Hark-9.9.9-windows-x64-setup.exe".into();
            assert!(!release.has_installable_asset());
            // Obsolete Intel assets must never be selected for a Mac update.
            release.asset_name = "Hark-9.9.9-macos-x64.dmg".into();
            assert!(!release.has_installable_asset());
        }
    }

    #[test]
    fn has_windows_asset_reflects_url() {
        assert!(info().has_windows_asset());
        let mut no_asset = info();
        no_asset.asset_url = String::new();
        assert!(!no_asset.has_windows_asset());
    }
}
