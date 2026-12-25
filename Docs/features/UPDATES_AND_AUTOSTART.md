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

Hark checks GitHub Releases for a newer version. Windows runs a signed Inno Setup installer, macOS replaces a verified app bundle, and Linux leaves installation to the package manager. Launch at login is a separate preference ([lib.rs:1-24](../../crates/hark-update/src/lib.rs#L1-L24), [autostart](../../crates/hark-autostart/src/lib.rs#L1-L26)).

Workers check for releases, download the package and verify the native signature and detached ML-DSA-87 signature policy. Download or verification failure leaves the current version running ([update.rs:183-232](../../crates/hark-app/src/update.rs#L183-L232), [lib.rs:49-59](../../crates/hark-update/src/lib.rs#L49-L59)).

**Restart waits for work to finish.** A worker prepares the installer. Hark rechecks whether it can restart, closes the UI normally and waits for pending storage writes before launching Setup or the Mac helper ([app.rs:200-226](../../crates/hark-app/src/app.rs#L200-L226), [update.rs:88-105](../../crates/hark-app/src/update.rs#L88-L105), [main.rs:109-128](../../crates/hark-app/src/main.rs#L109-L128)).

```mermaid
graph TD
    A["Check GitHub Releases"] --> B{"Newer version?"}
    B -->|"No"| C["Up to date"]
    B -->|"Manual install"| D["View release"]
    B -->|"Install"| E["Download and verify"]
    E -->|"Failed"| F["Report failure"]
    E -->|"Verified"| G["Ready"]
    G -->|"Restart available and requested"| H["Prepare installer"]
    H -->|"Failed"| F
    H -->|"New work pending"| G
    H -->|"Clear"| I["Close UI normally"]
    I --> J{"Storage drained?"}
    J -->|"No confirmation"| K["Try reopening Hark"]
    J -->|"Yes or no storage"| L["Launch installer"]
    L -->|"Launch failed"| K
    L -->|"Started"| M["Exit outgoing process"]
```

Windows passes `/SILENT /SUPPRESSMSGBOXES /NORESTART /relaunch=yes`. Setup updates the files and uninstall record together, then relaunches Hark with `--hidden --relaunched-after-update` ([lib.rs:78-95](../../crates/hark-update/src/lib.rs#L78-L95), [lib.rs:270-305](../../crates/hark-update/src/lib.rs#L270-L305), [hark.iss:117-133](../../installer/hark.iss#L117-L133), [hark.iss:152-157](../../installer/hark.iss#L152-L157)).

Sources: [update.rs:234-246](../../crates/hark-app/src/update.rs#L234-L246), [update.rs:274-319](../../crates/hark-app/src/update.rs#L274-L319), [shell.rs:155-178](../../crates/hark-app/src/ui/shell.rs#L155-L178), [main.rs:109-141](../../crates/hark-app/src/main.rs#L109-L141)
<!-- END:AUTOGEN hark_11_updates_autostart_overview -->

---

<!-- BEGIN:AUTOGEN hark_11_updates_autostart_checker -->
## Update Checker

`hark_update::check` queries `BoardPandas/Hark` at `releases/latest`, excluding drafts and prereleases. It parses the tag as SemVer and returns `Ok(None)` unless the release is newer than the running version. Both check and download send a versioned `User-Agent` ([lib.rs:61-76](../../crates/hark-update/src/lib.rs#L61-L76), [lib.rs:178-203](../../crates/hark-update/src/lib.rs#L178-L203), [lib.rs:245-251](../../crates/hark-update/src/lib.rs#L245-L251)).

For a newer version, Hark looks for the installer suffix `-windows-x64-setup.exe` or the Apple Silicon image suffix `-macos-arm64.dmg`, then matches the detached signature by exact name ([lib.rs:205-212](../../crates/hark-update/src/lib.rs#L205-L212), [lib.rs:325-345](../../crates/hark-update/src/lib.rs#L325-L345)).

```rust
    let asset = release
        .assets
        .iter()
        .find(|a| platform_asset_suffix().is_some_and(|suffix| a.name.ends_with(suffix)));
    let sig_asset = asset.and_then(|a| {
        let wanted = signature_asset_name(&a.name);
        release.assets.iter().find(|s| s.name == wanted)
    });
```

Windows builds before 0.39.0 look for the retired portable `-windows-x64.exe` download. To cross that version, run the installer once by hand ([CHANGELOG-archive.md:266-287](../../CHANGELOG-archive.md#L266-L287), [lib.rs:468-483](../../crates/hark-update/src/lib.rs#L468-L483)).

| `ReleaseInfo` fields | Contents |
|---|---|
| `version`, `tag` | Normalized SemVer and original tag ([lib.rs:125-131](../../crates/hark-update/src/lib.rs#L125-L131)). |
| `notes`, `html_url` | Release notes, possibly empty, and the release page for manual installation ([lib.rs:132-135](../../crates/hark-update/src/lib.rs#L132-L135)). |
| `asset_name`, `asset_url` | Selected asset filename and direct URL, empty if unmatched ([lib.rs:136-139](../../crates/hark-update/src/lib.rs#L136-L139)). |
| `signature_name`, `signature_url` | Detached `<asset_name>.mldsa87.sig` filename and direct URL, empty if absent ([lib.rs:140-144](../../crates/hark-update/src/lib.rs#L140-L144)). |

The UI requires both a matching asset and a supported installation. Downloads have a 600-second timeout. Windows stages `<asset_name>.download` beside the executable. macOS stages an exclusive temporary DMG outside the signed bundle ([update.rs:169-173](../../crates/hark-app/src/update.rs#L169-L173), [lib.rs:97-99](../../crates/hark-update/src/lib.rs#L97-L99), [lib.rs:235-260](../../crates/hark-update/src/lib.rs#L235-L260), [lib.rs:307-337](../../crates/hark-update/src/lib.rs#L307-L337)).

**Linux users** can choose **View release**, quit Hark, install the newly downloaded package with their package manager and reopen Hark. A downloaded package adds no update repository. Portable installs require repeating the tarball installation steps ([updates.rs:86-104](../../crates/hark-app/src/ui/settings/updates.rs#L86-L104), [LINUX.md:98-109](../../packaging/LINUX.md#L98-L109)).

Sources: [lib.rs:125-157](../../crates/hark-update/src/lib.rs#L125-L157), [lib.rs:178-233](../../crates/hark-update/src/lib.rs#L178-L233), [lib.rs:325-352](../../crates/hark-update/src/lib.rs#L325-L352)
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

Mac self-updates require Apple Silicon and a signed installation in a writable location. Hark checks the bundle identifier and installed Developer ID team with codesign and checks Gatekeeper acceptance. The worker verifies both the mounted bundle and the copy. After shutdown the helper waits for the outgoing process, rechecks the copied app and keeps the previous bundle available for rollback if replacement or relaunch fails ([lib.rs:325-345](../../crates/hark-update/src/lib.rs#L325-L345), [macos.rs:105-161](../../crates/hark-update/src/macos.rs#L105-L161), [macos.rs:169-212](../../crates/hark-update/src/macos.rs#L169-L212), [macos-install.sh:11-46](../../crates/hark-update/src/macos-install.sh#L11-L46)).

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

The banner and **Settings → Updates** share one `Updater`. Workers send results over a channel and wake the main window ([update.rs:249-283](../../crates/hark-app/src/update.rs#L249-L283), [app.rs:200-226](../../crates/hark-app/src/app.rs#L200-L226)).

| Phase | What the user sees |
|---|---|
| `Idle`, `Checking`, `UpToDate` | Starting a check clears the banner. Settings shows progress and the result, including any check failure ([update.rs:183-200](../../crates/hark-app/src/update.rs#L183-L200), [updates.rs:21-35](../../crates/hark-app/src/ui/settings/updates.rs#L21-L35), [updates.rs:53-62](../../crates/hark-app/src/ui/settings/updates.rs#L53-L62)). |
| `Available` | A newer release opens the banner again. **Install** requires a matching asset and a supported installation. Otherwise **View release** opens the release page ([update.rs:298-305](../../crates/hark-app/src/update.rs#L298-L305), [shell.rs:166-178](../../crates/hark-app/src/ui/shell.rs#L166-L178)). |
| `Installing`, `Ready` | After download and verification, the banner offers **Restart now** and Settings offers **Restart to finish**. If work is pending, both show what needs attention in place of the restart button ([shell.rs:92-106](../../crates/hark-app/src/ui/shell.rs#L92-L106), [shell.rs:155-165](../../crates/hark-app/src/ui/shell.rs#L155-L165), [updates.rs:106-119](../../crates/hark-app/src/ui/settings/updates.rs#L106-L119)). |
| `Restarting` | Both surfaces show restart preparation. Windows checks the staged installer can be opened. On macOS a worker mounts the DMG, verifies and copies the bundle, then verifies the copy ([updates.rs:63-77](../../crates/hark-app/src/ui/settings/updates.rs#L63-L77), [lib.rs:296-305](../../crates/hark-update/src/lib.rs#L296-L305), [macos.rs:169-212](../../crates/hark-update/src/macos.rs#L169-L212)). |
| `Failed` | Unless dismissed, the banner shows download, verification or preparation errors. **Details** opens Updates, where **Check for updates** starts another check ([shell.rs:112-116](../../crates/hark-app/src/ui/shell.rs#L112-L116), [shell.rs:179-190](../../crates/hark-app/src/ui/shell.rs#L179-L190), [updates.rs:21-35](../../crates/hark-app/src/ui/settings/updates.rs#L21-L35)). |

### Restart and cleanup

1. **Finish pending work.** Hark checks before and after preparation for active meetings, processing jobs, exports, unsaved edits, active or retiring dictation workers, model loading and unresolved dictation in History. Before shutdown it [reserves idle input](../../crates/hark-app/src/pipeline.rs#L196-L203) so a new dictation and the update cannot both start. If work starts during preparation, Hark returns to `Ready` and keeps the prepared update for another manual restart ([app.rs:200-216](../../crates/hark-app/src/app.rs#L200-L216), [pipeline.rs:164-183](../../crates/hark-app/src/pipeline.rs#L164-L183), [update.rs:234-246](../../crates/hark-app/src/update.rs#L234-L246), [update.rs:285-294](../../crates/hark-app/src/update.rs#L285-L294), [update.rs:390-415](../../crates/hark-app/src/update.rs#L390-L415)).
2. **Save before launch.** After the UI closes, the main thread waits up to 15 seconds for storage to confirm its queue drained if a confirmation channel exists. A timeout, disconnect or failed drain cancels installation. [Meeting edit receipts](../../crates/hark-app/src/storage/commits.rs) distinguish pending writes from saved changes. If this wait or the installer launch fails, Hark tries to reopen the current version with an error banner ([update.rs:88-105](../../crates/hark-app/src/update.rs#L88-L105), [main.rs:109-141](../../crates/hark-app/src/main.rs#L109-L141), [app.rs:156-163](../../crates/hark-app/src/app.rs#L156-L163), [update.rs:417-482](../../crates/hark-app/src/update.rs#L417-L482)).
3. **Remove temporary files.** Hark attempts to remove abandoned downloads and the Mac DMG after handoff. Windows leaves the file for Setup. On startup, the single-instance owner runs a worker targeting only the installed `Hark.exe` version's matching `.download` file. It skips reparse points, requires an exclusive delete-on-close handle and retries access or lock errors up to 60 times at one-second intervals. A busy file can be retried next launch ([update.rs:80-85](../../crates/hark-app/src/update.rs#L80-L85), [update.rs:107-115](../../crates/hark-app/src/update.rs#L107-L115), [main.rs:93-105](../../crates/hark-app/src/main.rs#L93-L105), [cleanup.rs:8-75](../../crates/hark-update/src/cleanup.rs#L8-L75)).
<!-- END:AUTOGEN hark_11_updates_autostart_appglue -->

---

<!-- BEGIN:AUTOGEN hark_11_updates_autostart_autostart -->
## Launch at Login

Hark applies the launch preference after a successful settings load or save. A failed load leaves registration alone. Hark logs registration failures and continues startup or the save ([app.rs:107-116](../../crates/hark-app/src/app.rs#L107-L116), [mod.rs:236-242](../../crates/hark-app/src/ui/settings/mod.rs#L236-L242), [app.rs:487-493](../../crates/hark-app/src/app.rs#L487-L493)).

Windows and Linux login commands pass `--hidden`. A second launch from a login command or the updater leaves the running instance alone. A manual second launch asks the running instance to open History. macOS reopen events reach the same activation handler even when LaunchServices starts no second process ([main.rs:50-83](../../crates/hark-app/src/main.rs#L50-L83), [app.rs:165-171](../../crates/hark-app/src/app.rs#L165-L171), [app.rs:460-485](../../crates/hark-app/src/app.rs#L460-L485)).

| Platform | Registration and diagnostics |
|---|---|
| Windows | Setup seeds a missing value only on a fresh install without retained settings ([hark.iss:98-108](../../installer/hark.iss#L98-L108), [hark.iss:135-150](../../installer/hark.iss#L135-L150)). Hark writes its quoted executable path to the current user's `Run` value. Disabling deletes the value. The diagnostic checks the command against the current executable. Task Manager controls the separate startup approval flag ([lib.rs:3-12](../../crates/hark-autostart/src/lib.rs#L3-L12), [lib.rs:72-110](../../crates/hark-autostart/src/lib.rs#L72-L110)). |
| Linux | Hark writes `$XDG_CONFIG_HOME/autostart/hark.desktop`, falling back to `~/.config/autostart/hark.desktop` when the variable is empty, unset or relative. The old nested `hark/autostart` entry stays untouched ([linux.rs:18-27](../../crates/hark-autostart/src/linux.rs#L18-L27), [lib.rs:299-312](../../crates/hark-config/src/lib.rs#L299-L312), [linux.rs:336-365](../../crates/hark-autostart/src/linux.rs#L336-L365)). |
| macOS | Hark registers the app through `SMAppService`. When macOS requires approval the user can grant it in Login Items ([macos.rs:5-36](../../crates/hark-autostart/src/macos.rs#L5-L36)). |

### Linux launcher safeguards

- Hark edits or deletes only regular files marked `X-Hark-Managed=true` in the main `[Desktop Entry]` section. Matching commands and unrelated launchers stay untouched ([linux.rs:42-52](../../crates/hark-autostart/src/linux.rs#L42-L52), [linux.rs:76-99](../../crates/hark-autostart/src/linux.rs#L76-L99)).
- Moving the executable replaces only the main command and Hark path fields. Desktop overrides such as `Hidden=true`, `X-GNOME-Autostart-enabled=false`, `OnlyShowIn` and separate desktop actions survive the repair ([linux.rs:172-207](../../crates/hark-autostart/src/linux.rs#L172-L207), [linux.rs:444-474](../../crates/hark-autostart/src/linux.rs#L444-L474)).
- After an upgrade replaces the running executable, Hark uses the path without the kernel's ` (deleted)` suffix only if it finds an executable replacement. Otherwise it preserves the previous entry. A real filename ending in that suffix is recognized by device and inode ([linux.rs:213-239](../../crates/hark-autostart/src/linux.rs#L213-L239)).
- The quoted `Exec` command doubles literal percent signs and uses `/usr/bin/env --` for paths containing them. Paths that launchers parse inconsistently, such as those containing a dollar sign or backslash, use a uniquely named symlink. The diagnostic checks both the command and the link target ([linux.rs:54-76](../../crates/hark-autostart/src/linux.rs#L54-L76), [linux.rs:149-163](../../crates/hark-autostart/src/linux.rs#L149-L163), [linux.rs:249-254](../../crates/hark-autostart/src/linux.rs#L249-L254), [linux.rs:281-304](../../crates/hark-autostart/src/linux.rs#L281-L304)).
- A failed write rolls back the new symlink. Hark removes the previous link only after changing the desktop file successfully and only if the link still points to the original target ([linux.rs:100-110](../../crates/hark-autostart/src/linux.rs#L100-L110), [linux.rs:121-145](../../crates/hark-autostart/src/linux.rs#L121-L145)).
<!-- END:AUTOGEN hark_11_updates_autostart_autostart -->

---

## Regression tests to keep

These fail on mistakes that would otherwise be silent. No test covers the decision in `check` that a release is newer than the running version.

- `installer_output_name_matches_the_asset_we_look_for` ([hark-update/src/lib.rs](../../crates/hark-update/src/lib.rs)): a renamed installer would stop updates without an error.
- `a_different_publisher_is_refused_even_though_it_is_validly_signed` ([hark-update/src/verify.rs](../../crates/hark-update/src/verify.rs)): only our own signature is trusted.
