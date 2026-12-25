<!-- PAGE_ID: hark_11_updates_autostart -->
<details>
<summary>Relevant source files</summary>

The following files were used as evidence for this page:

- [crates/hark-update/src/lib.rs](../../crates/hark-update/src/lib.rs)
- [crates/hark-update/src/verify.rs](../../crates/hark-update/src/verify.rs)
- [crates/hark-update/src/pq.rs](../../crates/hark-update/src/pq.rs)
- [keys/release-mldsa87.pub](../../keys/release-mldsa87.pub)
- [crates/hark-autostart/src/lib.rs:1-204](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L1-L204)
- [crates/hark-app/src/update.rs](../../crates/hark-app/src/update.rs)

</details>

# Updates and Autostart

> **Related Pages**: [Desktop UI](DESKTOP_UI.md), [Release and Packaging](../operations/RELEASE_AND_PACKAGING.md), [Overview](../OVERVIEW.md)

---

<!-- BEGIN:AUTOGEN hark_11_updates_autostart_overview -->
## Overview

Hark ships on Windows as a signed Inno Setup installer, `Hark-<version>-windows-x64-setup.exe`, published as a GitHub release asset ([lib.rs:11](../../crates/hark-update/src/lib.rs#L11)). A separate crate, `hark-autostart`, registers Hark to launch hidden into the tray at login by writing directly to the Windows `Run` registry key ([lib.rs:1-5](../../crates/hark-autostart/src/lib.rs#L1-L5)).

The update lifecycle has four stages, each blocking and run on a worker thread so the UI thread never stalls: check the GitHub Releases API against the running SemVer, download the signed installer (and its detached `.mldsa87.sig` signature when published) next to the running exe, verify both its native OS signature (Windows Authenticode + publisher match, or macOS codesign + Gatekeeper + Team ID match) and its post-quantum FIPS 204 **ML-DSA-87** signature against `keys/release-mldsa87.pub` via the cross-platform `verify_release` entry point, then start the installer and exit ([lib.rs](../../crates/hark-update/src/lib.rs), [pq.rs](../../crates/hark-update/src/pq.rs)). Linux falls back to the release page (where detached `.mldsa87.sig` files can be verified with `hark-pq-sign verify`); macOS selects an Apple Silicon `-macos-arm64.dmg` and verifies its app bundle plus ML-DSA-87 signature before self-installing ([verify.rs:18-23](../../crates/hark-update/src/verify.rs#L18-L23)).

**The last stage is an install, not a swap.** Earlier versions downloaded a portable `.exe` and replaced the running image with `self-replace`. That updated the binary while leaving Inno's uninstall record pinned at whatever version first installed Hark, so Add or remove programs and the running build disagreed after every update ([lib.rs:22-29](../../crates/hark-update/src/lib.rs#L22-L29)). `install` now starts the downloaded installer with `/SILENT /SUPPRESSMSGBOXES /NORESTART /relaunch=yes` and returns so the caller can exit ([lib.rs:74-79](../../crates/hark-update/src/lib.rs#L74-L79)), and the asset picker matches `-windows-x64-setup.exe` rather than the portable name ([lib.rs:67](../../crates/hark-update/src/lib.rs#L67)).

Exiting promptly is part of the contract: Windows will not overwrite a running image, so `hark.iss` sets `CloseApplications=yes` and lets the Restart Manager close Hark ([hark.iss:63](../../installer/hark.iss#L63)). Because the installer's interactive launch entry is `skipifsilent`, a silent update would otherwise finish with Hark closed and nothing restarting it; a second `[Run]` entry gated on `RelaunchRequested` starts it again with `--hidden --relaunched-after-update` ([hark.iss:112-120](../../installer/hark.iss#L112-L120)).

```mermaid
graph TD
    A["Startup or manual check"] --> B["Query GitHub releases/latest"]
    B --> C{"Newer than running version?"}
    C -->|"No"| D["Up to date"]
    C -->|"Yes"| E["Download signed installer"]
    E --> F["Verify Authenticode + signer"]
    F --> G{"Signature valid?"}
    G -->|"No"| H["Fail, stay on running build"]
    G -->|"Yes"| I["Start installer silently"]
    I --> J["Hark exits, Restart Manager closes it"]
    J --> K["Setup replaces files"]
    K --> L["Setup relaunches Hark hidden"]
```

Sources: [lib.rs:1-29](../../crates/hark-update/src/lib.rs#L1-L29), [lib.rs:67-79](../../crates/hark-update/src/lib.rs#L67-L79), [lib.rs:259-263](../../crates/hark-update/src/lib.rs#L259-L263), [verify.rs:18-23](../../crates/hark-update/src/verify.rs#L18-L23), [hark.iss:63](../../installer/hark.iss#L63), [hark.iss:112-120](../../installer/hark.iss#L112-L120)
<!-- END:AUTOGEN hark_11_updates_autostart_overview -->

---

<!-- BEGIN:AUTOGEN hark_11_updates_autostart_checker -->
## Update Checker

`hark_update::check` asks the GitHub Releases API for the latest release of `BoardPandas/Hark` and compares its tag, parsed as SemVer, against `current_version` (typically `env!("CARGO_PKG_VERSION")`) ([lib.rs:112-158](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L112-L158)). It calls `releases/latest`, which GitHub excludes drafts and prereleases from, so only real published releases are ever offered ([lib.rs:115-117](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L115-L117)).

```rust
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
        return Ok(None);
    }
    // ...picks the Windows asset and builds ReleaseInfo
}
```

Sources: [lib.rs:118-158](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L118-L158)

GitHub requires a `User-Agent` header on every API request or it returns 403, so `check` and `download` both set one derived from the crate's own version (`hark-update/<version> (BoardPandas/Hark)`) ([lib.rs:32-37](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L32-L37)). The published asset is matched by filename suffix (`-windows-x64-setup.exe`), not an exact name, so a version bump in the middle of the filename never breaks the picker ([lib.rs:59-67](../../crates/hark-update/src/lib.rs#L59-L67), [lib.rs:184-186](../../crates/hark-update/src/lib.rs#L184-L186)). The suffix was `-windows-x64.exe` until 0.39.0, when the portable build stopped being published. The two do not overlap — the installer's name ends `-setup.exe` — so a build from before that change, meeting a release from after it, matches nothing and falls back to offering the release page ([lib.rs:59-66](../../crates/hark-update/src/lib.rs#L59-L66)). `Ok(None)` is returned when the release is not strictly newer, so callers cannot show a stale or same-version update prompt ([lib.rs:133-137](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L133-L137)).

`ReleaseInfo` is the shared shape both the checker and the app UI operate on:

| Field | Type | Purpose |
|---|---|---|
| `version` | `String` | Normalized SemVer, e.g. `0.14.0` ([lib.rs:71-73](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L71-L73)) |
| `tag` | `String` | The raw git tag, e.g. `v0.14.0` ([lib.rs:74-75](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L74-L75)) |
| `notes` | `String` | Release notes body, may be empty ([lib.rs:76-77](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L76-L77)) |
| `html_url` | `String` | Release page URL, used for the "view release" fallback path ([lib.rs:78-79](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L78-L79)) |
| `asset_name` / `asset_url` | `String` | Platform asset filename and direct download URL, empty when the release has no matching asset ([lib.rs](../../crates/hark-update/src/lib.rs)) |
| `signature_name` / `signature_url` | `String` | Matching detached ML-DSA-87 signature filename (`<asset_name>.mldsa87.sig`) and download URL when published beside the release asset ([lib.rs](../../crates/hark-update/src/lib.rs)) |

`ReleaseInfo::has_windows_asset()` reports whether `asset_url` is non-empty; the UI uses it to decide between self-install and opening the release page ([lib.rs:86-92](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L86-L92)). Once a release passes the version check, `download` streams the Windows asset to `<dir-of-running-exe>/<asset_name>.download`, staging it on the same volume the running exe lives on, which the later in-place swap requires ([lib.rs:160-187](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L160-L187)). Because a binary download can run far longer than the STT client's 15 s total timeout, the download request overrides it with a 600 s ceiling ([lib.rs:43-45](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L43-L45), [lib.rs:175](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L175)).

Sources: [lib.rs:1-158](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L1-L158), [lib.rs:160-187](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L160-L187)
<!-- END:AUTOGEN hark_11_updates_autostart_checker -->

---

<!-- BEGIN:AUTOGEN hark_11_updates_autostart_verify -->
## Signature Verification

Before a downloaded build is ever allowed to replace the running exe, `verify` runs two gates on Windows, both of which must pass (`crates/hark-update/src/verify.rs:1-9`):

1. **`WinVerifyTrust`**: confirms the file carries a valid Authenticode signature chaining to a trusted root, rejecting unsigned, tampered, or untrusted files ([verify.rs:61-117](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/verify.rs#L61-L117)).
2. **Signer-subject match**: the downloaded exe's signer must equal the *running* exe's signer, so a validly-signed binary from a different publisher is still refused ([verify.rs:26-48](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/verify.rs#L26-L48)).

This design self-anchors to whoever signed the already-installed copy; no certificate string is hardcoded in the app ([verify.rs:7-9](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/verify.rs#L7-L9)). If the running exe itself is unsigned (a dev build), the signer match cannot anchor, so `verify` falls back to the trusted-signature check alone and logs a warning rather than silently accepting or hard-failing ([verify.rs:41-47](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/verify.rs#L41-L47)):

```rust
match std::env::current_exe().ok().and_then(|p| signer_subject(&p).ok()) {
    Some(running_signer) if running_signer == staged_signer => {
        log::info!("update signer verified: {staged_signer}");
        Ok(())
    }
    Some(running_signer) => Err(UpdateError::Verification(format!(
        "downloaded update is signed by \"{staged_signer}\", not the running app's publisher \"{running_signer}\""
    ))),
    None => {
        log::warn!(
            "running exe is unsigned; accepting update on trusted-signature check alone \
             (downloaded signer: {staged_signer})"
        );
        Ok(())
    }
}
```

Sources: [verify.rs:25-49](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/verify.rs#L25-L49)

The signer subject is read from the exe's embedded PKCS#7 signature via `CryptQueryObject` and `CryptMsgGetParam`, then resolved to a certificate in the query's store with `CertFindCertificateInStore` and rendered as a simple display name with `CertGetNameStringW` ([verify.rs:121-200](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/verify.rs#L121-L200), [verify.rs:203-220](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/verify.rs#L203-L220)).

Mac self-updates are supported only on Apple Silicon; obsolete Intel DMGs are never selected. macOS verifies the downloaded app with codesign and Gatekeeper, requires the same bundle identifier and Developer ID Team ID as the installed copy, and refuses an unsigned development build as an update trust anchor. A helper replaces the complete app bundle only after the outgoing process exits, preserving a backup for rollback and relaunching the replacement ([Mac update implementation](../../crates/hark-update/src/macos.rs)).

| Gate | API | Failure mode | Source |
|---|---|---|---|
| Trust chain | `WinVerifyTrust` | Non-zero status returns `UpdateError::Verification` with the hex status code | [verify.rs:91-115](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/verify.rs#L91-L115) |
| Signer identity | `CertFindCertificateInStore` + subject compare | Mismatched signer, or no embedded signature at all, returns `UpdateError::Verification` | [verify.rs:154-192](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/verify.rs#L154-L192) |
| Post-quantum signature | `verify_pq` / `verify_release` (FIPS 204 ML-DSA-87 over domain-separated SHA-512 asset digest) | Missing, malformed, or invalid `.mldsa87.sig` returns `UpdateError::Verification` whenever `keys/release-mldsa87.pub` contains one or more pinned public keys; multiple pinned lines allow seamless key rotation | [pq.rs](../../crates/hark-update/src/pq.rs), [keys/release-mldsa87.pub](../../keys/release-mldsa87.pub) |

**Defense-in-depth post-quantum verification.** Native Authenticode and Apple Developer ID signatures rely on classical RSA/ECDSA roots controlled by Microsoft and Apple. `verify_release` therefore layers `hark_crypto::mldsa` (FIPS 204 **ML-DSA-87**, NIST Level 5 / CNSA 2.0) on top of the OS gate rather than replacing it: `keys/release-mldsa87.pub` is compiled into `hark-update` via `include_str!`. Before the first production ML-DSA-87 key is provisioned (when the file contains only comments), `verify_pq` logs a warning and defers to OS verification alone; once any public key is pinned, a valid `.mldsa87.sig` matching a pinned key is strictly mandatory ([pq.rs](../../crates/hark-update/src/pq.rs), [hark-crypto/src/mldsa.rs](../../crates/hark-crypto/src/mldsa.rs)).

Sources: [verify.rs](../../crates/hark-update/src/verify.rs), [pq.rs](../../crates/hark-update/src/pq.rs), [keys/release-mldsa87.pub](../../keys/release-mldsa87.pub)
<!-- END:AUTOGEN hark_11_updates_autostart_verify -->

---

<!-- BEGIN:AUTOGEN hark_11_updates_autostart_appglue -->
## App Integration

`hark-app`'s `update.rs` owns a single `Updater` state machine shared by the startup banner and the Settings section, so both surfaces always agree on where the update is in its lifecycle ([update.rs:1-4](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L1-L4)). Network and disk work run on detached worker threads and report back over an `mpsc` channel; the UI thread only drains results in `Updater::poll`, called every frame, and never blocks ([update.rs:6-11](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L6-L11), [update.rs:196-227](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L196-L227)).

`Phase` models every stage the UI can render:

| Phase | Meaning | Source |
|---|---|---|
| `Idle` | Nothing attempted this session | [update.rs:25-26](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L25-L26) |
| `Checking` | A check is in flight | [update.rs:27-28](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L27-L28) |
| `UpToDate` | Checked, running build is current | [update.rs:29-30](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L29-L30) |
| `Available(ReleaseInfo)` | A newer release exists | [update.rs:31-32](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L31-L32) |
| `Installing(ReleaseInfo)` | Downloading + verifying the newer release | [update.rs:33-34](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L33-L34) |
| `Ready { release, staged }` | Verified and staged; a restart finishes the update | [update.rs:35-39](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L35-L39) |
| `Failed(String)` | Last check or install failed, message is user-facing | [update.rs:40-41](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L40-L41) |

`start_check` and `start_install` each build a fresh `reqwest::blocking::Client` per operation via `hark_stt::shared_client()` (using `hark-crypto`'s PQ TLS 1.3 policy) rather than sharing the pipeline's hot-path client, since update checks are rare and off the latency-critical path. During `start_install`, after downloading the platform asset, the worker fetches the matching detached `.mldsa87.sig` into memory (bounded to 64 KiB) via `hark_update::download_signature` when `signature_url` is present and validates the staged asset with `hark_update::verify_release` before entering `Ready` ([update.rs](../../crates/hark-app/src/update.rs), [pq.rs](../../crates/hark-update/src/pq.rs)). Both are no-ops while `is_busy()` is already true, which is `true` exactly during `Checking` or `Installing`.

`can_self_install()` requires an asset for the current platform and a supported installation. Signed, writable installed Mac bundles can self-update; development builds and read-only locations use “View release.” Windows uses the signed installer; Linux uses its package manager ([app integration](../../crates/hark-app/src/update.rs)).



The startup banner and the Settings page share `banner_visible()`, which only raises the banner for `Available`, `Installing`, or `Ready`, and stays hidden once the user calls `dismiss_banner()` until the next successful check re-arms it ([update.rs:96-109](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L96-L109), [update.rs:207-210](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L207-L210)). `restart()` calls `hark_update::install` and then exits the process immediately; there is no relaunch step here, because Setup starts Hark again itself once it has replaced the files ([update.rs:183-193](../../crates/hark-app/src/update.rs#L183-L193)). Exiting is the contract rather than tidiness: Windows will not overwrite a running image, and lingering only means waiting to be closed by the Restart Manager. If the installer cannot be started at all, the phase lands back in `Failed` with the reason, and the running build is untouched ([update.rs:188-191](../../crates/hark-app/src/update.rs#L188-L191)).

Sources: [update.rs:1-228](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-app/src/update.rs#L1-L228)
<!-- END:AUTOGEN hark_11_updates_autostart_appglue -->

---

<!-- BEGIN:AUTOGEN hark_11_updates_autostart_autostart -->
## Launch at Login

`hark-autostart` manages a value named `Hark` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, whose data is the quoted current-exe path plus a `--hidden` flag ([lib.rs:1-7](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L1-L7), [lib.rs:26-33](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L26-L33)). The Settings toggle drives `reconcile(enabled)`: enabling writes or overwrites the value, self-healing a stale path after an in-place upgrade; disabling deletes it ([lib.rs:44-48](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L44-L48), [lib.rs:81-88](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L81-L88)):

```rust
pub(super) fn reconcile(enabled: bool) -> Result<(), Error> {
    if enabled {
        let exe = current_exe()?;
        write_value(RUN_SUBKEY, RUN_VALUE_NAME, &command_for(&exe))
    } else {
        remove_value(RUN_SUBKEY, RUN_VALUE_NAME)
    }
}
```

Sources: [lib.rs:81-88](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L81-L88)

The crate deliberately touches only the `Run` *value*, never the `StartupApproved\Run` flag Windows uses to record a Task Manager "disable". A user who turns Hark off in Task Manager stays in control: the `Run` value is still present but Windows ignores it, and the app never rewrites the approval flag to override that choice ([lib.rs:9-13](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L9-L13)). Writing the key in-process via the `winreg` crate is deliberate too: the release binary is windowless (`windows_subsystem = "windows"`), so shelling out to `reg.exe` or PowerShell would flash a focus-stealing console window, a documented LL-G HIGH-severity gotcha ([lib.rs:14-18](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L14-L18)).

| Function | Behavior | Source |
|---|---|---|
| `reconcile(enabled)` | Idempotent: enabling twice rewrites the same value; disabling when absent is a no-op | [lib.rs:46-48](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L46-L48) |
| `is_enabled()` | True when the startup entry exists and points at the current exe; used for diagnostics/tests only, nothing on the hot path reads the registry | [lib.rs:50-55](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L50-L55), [lib.rs:90-96](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L90-L96) |
| `remove_value` | Deletes the value if present; a missing subkey or value is treated as success | [lib.rs:106-120](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L106-L120) |
| `read_value` | Returns `None` when either the subkey or the value is absent, never errors on "not configured" | [lib.rs:122-136](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L122-L136) |

macOS registers the bundled app with `SMAppService.mainApp`. Settings controls registration; system approval requirements are reported with guidance to Login Items. A bare `cargo run` binary cannot register as a bundled login item ([autostart implementation](../../crates/hark-autostart/src/lib.rs)).

Sources: [lib.rs:1-204](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-autostart/src/lib.rs#L1-L204)
<!-- END:AUTOGEN hark_11_updates_autostart_autostart -->

---

## Regression tests to keep

These fail on mistakes that would otherwise be silent. No test covers the decision in `check` that a release is newer than the running version.

- `installer_output_name_matches_the_asset_we_look_for` ([hark-update/src/lib.rs](../../crates/hark-update/src/lib.rs)): a renamed installer would stop updates without an error.
- `a_different_publisher_is_refused_even_though_it_is_validly_signed` ([hark-update/src/verify.rs](../../crates/hark-update/src/verify.rs)): only our own signature is trusted.
