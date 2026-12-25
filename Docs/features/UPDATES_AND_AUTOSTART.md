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

The app checks, downloads, verifies and starts installation on workers. Before offering a restart, Hark checks the native signature and the detached ML-DSA-87 signature policy. A download or verification failure leaves the current version running and appears in the [update banner](#app-integration) unless dismissed ([update.rs:132-181](../../crates/hark-app/src/update.rs#L132-L181), [lib.rs:44-54](../../crates/hark-update/src/lib.rs#L44-L54), [update.rs:258-284](../../crates/hark-app/src/update.rs#L258-L284)).

On Windows, Setup updates the installed files and uninstall record together. Hark passes `/SILENT /SUPPRESSMSGBOXES /NORESTART /relaunch=yes` and exits after Setup starts. The installer relaunches Hark with `--hidden --relaunched-after-update` ([lib.rs:73-90](../../crates/hark-update/src/lib.rs#L73-L90), [hark.iss:117-140](../../installer/hark.iss#L117-L140)).

```mermaid
graph TD
    A["Startup or manual check"] --> B["Query GitHub releases/latest"]
    B --> C{"Newer than running version?"}
    C -->|"No"| D["Up to date"]
    C -->|"Install on Windows"| E["Download signed installer"]
    E --> F["Check native and detached signature policy"]
    F --> G{"Checks passed?"}
    G -->|"No"| H["Report failure"]
    G -->|"Yes"| I["Start installer silently"]
    I --> J["Hark exits"]
    J --> K["Setup replaces files"]
    K --> L["Setup relaunches Hark hidden"]
```

Sources: [Windows install](../../crates/hark-update/src/lib.rs#L267-L289), [restart handoff](../../crates/hark-app/src/update.rs#L192-L215), [installer](../../installer/hark.iss#L117-L140)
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

GitHub requires a `User-Agent` header on every API request or it returns 403, so `check` and `download` both set one derived from the crate's own version (`hark-update/<version> (BoardPandas/Hark)`) ([lib.rs:32-37](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L32-L37)). The published asset is matched by filename suffix (`-windows-x64-setup.exe`), not an exact name, so a version bump in the middle of the filename never breaks the picker ([lib.rs:67-71](../../crates/hark-update/src/lib.rs#L67-L71), [lib.rs:200-207](../../crates/hark-update/src/lib.rs#L200-L207)). The suffix was `-windows-x64.exe` until 0.39.0, when the portable build stopped being published. The two do not overlap — the installer's name ends `-setup.exe` — so a build from before that change, meeting a release from after it, matches nothing and falls back to offering the release page ([lib.rs:67-71](../../crates/hark-update/src/lib.rs#L67-L71)). `Ok(None)` is returned when the release is not strictly newer, so callers cannot show a stale or same-version update prompt ([lib.rs:133-137](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L133-L137)).

`ReleaseInfo` is the shared shape both the checker and the app UI operate on:

| Field | Type | Purpose |
|---|---|---|
| `version` | `String` | Normalized SemVer, e.g. `0.14.0` ([lib.rs:71-73](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L71-L73)) |
| `tag` | `String` | The raw git tag, e.g. `v0.14.0` ([lib.rs:74-75](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L74-L75)) |
| `notes` | `String` | Release notes body, may be empty ([lib.rs:76-77](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L76-L77)) |
| `html_url` | `String` | Release page URL, used for the "view release" fallback path ([lib.rs:78-79](https://github.com/BoardPandas/Hark/blob/1c1738716fa4cd758b0c26ec94d0873d1bc35ac1/crates/hark-update/src/lib.rs#L78-L79)) |
| `asset_name` / `asset_url` | `String` | Platform asset filename and direct download URL, empty when the release has no matching asset ([lib.rs](../../crates/hark-update/src/lib.rs)) |
| `signature_name` / `signature_url` | `String` | Matching detached ML-DSA-87 signature filename (`<asset_name>.mldsa87.sig`) and download URL when published beside the release asset ([lib.rs](../../crates/hark-update/src/lib.rs)) |

The UI checks both `ReleaseInfo::has_installable_asset()` and the installation's self-update capability. The download has a 600-second timeout. Windows stages `<asset_name>.download` beside the executable. macOS stages a temporary DMG outside the app bundle ([update.rs:118-122](../../crates/hark-app/src/update.rs#L118-L122), [lib.rs:92-94](../../crates/hark-update/src/lib.rs#L92-L94), [lib.rs:230-250](../../crates/hark-update/src/lib.rs#L230-L250), [lib.rs:291-298](../../crates/hark-update/src/lib.rs#L291-L298)).

Sources: [lib.rs:122-153](../../crates/hark-update/src/lib.rs#L122-L153), [lib.rs:173-228](../../crates/hark-update/src/lib.rs#L173-L228), [lib.rs:309-329](../../crates/hark-update/src/lib.rs#L309-L329)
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

The banner and **Settings → Updates** share one `Updater`. Workers send results over a channel and wake the main window. `App::logic` calls `Updater::poll` to apply the result ([update.rs:217-257](../../crates/hark-app/src/update.rs#L217-L257), [app.rs:529-535](../../crates/hark-app/src/app.rs#L529-L535)).

| Phase | What the user sees |
|---|---|
| `Idle`, `Checking`, `UpToDate` | Starting a check clears the banner. Settings shows progress and the result, including any check failure ([update.rs:132-149](../../crates/hark-app/src/update.rs#L132-L149), [updates.rs:21-35](../../crates/hark-app/src/ui/settings/updates.rs#L21-L35), [updates.rs:53-62](../../crates/hark-app/src/ui/settings/updates.rs#L53-L62)). |
| `Available` | Finding a newer release opens the banner again. **Install** requires a matching asset and a supported installation. Otherwise **View release** opens the release page ([update.rs:118-129](../../crates/hark-app/src/update.rs#L118-L129), [update.rs:263-276](../../crates/hark-app/src/update.rs#L263-L276), [shell.rs:157-180](../../crates/hark-app/src/ui/shell.rs#L157-L180)). |
| `Installing`, `Ready` | Hark downloads the asset and checks its signatures before offering **Restart now**. The restart worker prepares the handoff while the banner shows progress. Hark exits only after a successful handoff ([update.rs:166-181](../../crates/hark-app/src/update.rs#L166-L181), [update.rs:192-215](../../crates/hark-app/src/update.rs#L192-L215), [update.rs:258-262](../../crates/hark-app/src/update.rs#L258-L262)). |
| `Failed` | Download, verification and restart errors stay on the current page unless the banner was dismissed. **Details** opens the full message in Updates, where **Check for updates** starts another check ([shell.rs:104-135](../../crates/hark-app/src/ui/shell.rs#L104-L135), [shell.rs:170-180](../../crates/hark-app/src/ui/shell.rs#L170-L180), [update.rs:313-345](../../crates/hark-app/src/update.rs#L313-L345)). |

Hark attempts to remove the staged file if verification fails or the updater drops the result before delivery. A successful Windows handoff leaves the installer for Setup. On macOS the helper has already copied the app, so Hark can remove the DMG ([update.rs:52-79](../../crates/hark-app/src/update.rs#L52-L79), [update.rs:200-214](../../crates/hark-app/src/update.rs#L200-L214)).
<!-- END:AUTOGEN hark_11_updates_autostart_appglue -->

---

<!-- BEGIN:AUTOGEN hark_11_updates_autostart_autostart -->
## Launch at Login

Hark applies the launch preference after a successful settings load or save. A failed load leaves registration alone. Hark logs registration failures and continues startup or the save ([app.rs:99-109](../../crates/hark-app/src/app.rs#L99-L109), [mod.rs:236-242](../../crates/hark-app/src/ui/settings/mod.rs#L236-L242), [app.rs:449-455](../../crates/hark-app/src/app.rs#L449-L455)).

Windows and Linux login commands pass `--hidden`. A second launch from a login command or the updater leaves the running instance alone. A manual second launch asks it to open History ([app.rs:422-447](../../crates/hark-app/src/app.rs#L422-L447), [main.rs:55-85](../../crates/hark-app/src/main.rs#L55-L85)).

| Platform | Registration and diagnostics |
|---|---|
| Windows | Hark writes its quoted executable path to the current user's `Run` value. Disabling deletes the value. The diagnostic checks the command against the current executable. Task Manager controls the separate startup approval flag ([lib.rs:3-12](../../crates/hark-autostart/src/lib.rs#L3-L12), [lib.rs:72-110](../../crates/hark-autostart/src/lib.rs#L72-L110)). |
| Linux | Hark writes `$XDG_CONFIG_HOME/autostart/hark.desktop`, falling back to `~/.config/autostart/hark.desktop` when the variable is empty, unset or relative. The old nested `hark/autostart` entry stays untouched ([linux.rs:18-27](../../crates/hark-autostart/src/linux.rs#L18-L27), [lib.rs:299-312](../../crates/hark-config/src/lib.rs#L299-L312), [linux.rs:303-329](../../crates/hark-autostart/src/linux.rs#L303-L329)). |
| macOS | Hark registers the app through `SMAppService`. When macOS requires approval the user can grant it in Login Items ([macos.rs:5-36](../../crates/hark-autostart/src/macos.rs#L5-L36)). |

### Linux launcher safeguards

- Hark updates or deletes only regular desktop files marked `X-Hark-Managed=true`. A matching command needs no rewrite. An unrelated launcher or a user-created override stays in place ([linux.rs:42-52](../../crates/hark-autostart/src/linux.rs#L42-L52), [linux.rs:78-101](../../crates/hark-autostart/src/linux.rs#L78-L101)).
- After an upgrade replaces the running executable, Hark uses the path without the kernel's ` (deleted)` suffix only if it finds an executable replacement. Otherwise it preserves the previous entry. A real filename ending in that suffix is recognized by device and inode ([linux.rs:181-207](../../crates/hark-autostart/src/linux.rs#L181-L207)).
- The quoted `Exec` command doubles literal percent signs and uses `/usr/bin/env --` for paths containing them. Paths that launchers parse inconsistently, such as those containing a dollar sign or backslash, use a uniquely named symlink. The diagnostic checks both the command and the link target ([linux.rs:54-76](../../crates/hark-autostart/src/linux.rs#L54-L76), [linux.rs:149-163](../../crates/hark-autostart/src/linux.rs#L149-L163), [linux.rs:209-222](../../crates/hark-autostart/src/linux.rs#L209-L222), [linux.rs:249-272](../../crates/hark-autostart/src/linux.rs#L249-L272)).
- A failed write rolls back the new symlink. Hark removes the previous link only after changing the desktop file successfully and only if the link still points to the original target ([linux.rs:102-113](../../crates/hark-autostart/src/linux.rs#L102-L113), [linux.rs:121-145](../../crates/hark-autostart/src/linux.rs#L121-L145)).
<!-- END:AUTOGEN hark_11_updates_autostart_autostart -->

---

## Regression tests to keep

These fail on mistakes that would otherwise be silent. No test covers the decision in `check` that a release is newer than the running version.

- `installer_output_name_matches_the_asset_we_look_for` ([hark-update/src/lib.rs](../../crates/hark-update/src/lib.rs)): a renamed installer would stop updates without an error.
- `a_different_publisher_is_refused_even_though_it_is_validly_signed` ([hark-update/src/verify.rs](../../crates/hark-update/src/verify.rs)): only our own signature is trusted.
