# Releasing Hark

Hark ships as a signed Windows **installer** (`Hark-<version>-windows-x64-setup.exe`,
built from [`installer/hark.iss`](../installer/hark.iss) with Inno Setup), built
and published by [`.github/workflows/release.yml`](workflows/release.yml).
Signing uses Azure Trusted Signing (now branded "Artifact Signing").

A signed portable `Hark-<version>-windows-x64.exe` used to ship beside it and no
longer does. It was a second artifact of the same binary that left users with an
install Windows had no record of, and it was also what the in-app updater
self-replaced with — so an updated Hark disagreed with its own uninstall entry.
Updates now download this installer and run it (`hark-update`).

## Cutting a release

1. Land your changes on `main`, with `package.json` bumped and `CHANGELOG.md`
   updated (per `.claude/rules/commit-changelog.md`).
2. Tag the commit with a matching `v` + SemVer tag and push it:
   ```bash
   git tag v0.13.0
   git push origin v0.13.0
   ```
   The tag version must equal `package.json`'s `version`, or the workflow
   fails before building.
3. The workflow builds `hark-app` in release and signs the exe, then packages
   it into a per-user installer with Inno Setup 7, which the job downloads from
   Inno's GitHub releases (pinned by version and sha256) and unpacks as a
   portable copy, on GitHub-hosted runners and UTHER alike. ISCC signs the installer itself while compiling
   (its `SignTool`, via signtool + the Artifact Signing dlib), which is the only
   way the setup engine that setup.exe extracts to `%TEMP%` gets signed; a
   signature added afterwards covers the outer loader only, and Smart App
   Control then blocks the engine. CI runs the installer silently and checks
   that the extracted engine and `unins000.exe` are signed too. Every
   signature must be valid and timestamped. It publishes a GitHub release named
   `Hark <version>` with `Hark-<version>-windows-x64-setup.exe` attached — the
   only Windows download — plus auto-generated notes.

   The installer is per user (no admin), installs to `%LOCALAPPDATA%\Programs\Hark`,
   and seeds the launch-at-login registry entry the app then manages. See
   [`installer/hark.iss`](../installer/hark.iss); its `AppId` GUID is permanent
   (it keys upgrades and uninstall) and must never change.

`workflow_dispatch` (Actions tab, "Release") is a manual fallback: it takes an
existing tag and does the same build-sign-publish.

## Faster runners (optional)

Four repository variables (Settings > Secrets and variables > Actions >
Variables) move the jobs that compile onto faster machines. All are unset by
default, which means GitHub's standard runners. Deleting one switches back on the
next run.

| Variable | Jobs | Suggested value |
|---|---|---|
| `CI_WINDOWS_RUNNER` | CI's Windows legs (`rust`, `windows-clippy`), `windows-check`, `windows-clippy` | `blacksmith-8vcpu-windows-2025` |
| `CI_LINUX_RUNNER` | CI's Linux leg, `coverage`, `linux-check` | `blacksmith-8vcpu-ubuntu-2604` |
| `RELEASE_WINDOWS_RUNNER` | `windows-build` | `blacksmith-16vcpu-windows-2025` |
| `RELEASE_LINUX_RUNNER` | `linux-build`, `arch-build` | `blacksmith-16vcpu-ubuntu-2404` (must be 24.04; the job checks) |

Before setting one, make sure something answers to the label. For Blacksmith, an
organization admin installs its GitHub App and gives it this repository. A label
no runner answers to leaves the job queued. It does not fail.

The two `RELEASE_*` variables decide which machine compiles the binaries that
ship. Signing, notarization and publishing never use these variables: `windows`,
`macos`, `linux`, `arch` and `release` keep their own runners.

## Required GitHub Actions secrets

Synced from Doppler into the repo's Actions secrets. The workflow reads these
exact names:

| Secret | What it is |
|---|---|
| `AZURE_CLIENT_ID` | Service principal (app registration) client ID |
| `AZURE_TENANT_ID` | Entra tenant ID |
| `AZURE_CLIENT_SECRET` | Service principal client secret |
| `AZURE_TRUSTED_SIGNING_ENDPOINT` | Region endpoint, e.g. `https://eus.codesigning.azure.net/` (must match the account's region, or signing 403s) |
| `AZURE_TRUSTED_SIGNING_ACCOUNT_NAME` | Trusted Signing account name |
| `AZURE_TRUSTED_SIGNING_CERT_PROFILE_NAME` | Certificate profile name |
| `HARK_MLDSA87_SIGNING_KEY` | Base64 PKCS#8 FIPS 204 ML-DSA-87 private key for detached post-quantum `.mldsa87.sig` signatures (matching `keys/release-mldsa87.pub`) |

### Provisioning the ML-DSA-87 post-quantum release key

1. Generate a FIPS 204 ML-DSA-87 keypair locally:
   ```bash
   cargo run --release -p hark-crypto --bin hark-pq-sign -- \
     keygen --priv hark-mldsa87.priv --pub keys/release-mldsa87.pub
   ```
2. Store the contents of `hark-mldsa87.priv` in Doppler / GitHub Actions secret `HARK_MLDSA87_SIGNING_KEY` and securely delete the local `hark-mldsa87.priv` file.
3. Commit `keys/release-mldsa87.pub`. Once populated, CI signs and verifies Windows, macOS, and Linux release assets automatically, and `hark-update` enforces ML-DSA-87 verification alongside OS Authenticode / Apple notarization. Keep the old public key line above the new one in `keys/release-mldsa87.pub` during key rotation.

If the Doppler config uses different key names, either rename them in Doppler
or adjust the `secrets.*` references in the workflow.

## One-time Azure setup

- The service principal needs the **Trusted Signing Certificate Profile
  Signer** role, scoped to the certificate profile (or an account/resource
  group above it):
  ```bash
  az role assignment create \
    --assignee <sp-object-id> \
    --role "Trusted Signing Certificate Profile Signer" \
    --scope "/subscriptions/<sub>/resourceGroups/<rg>/providers/Microsoft.CodeSigning/codeSigningAccounts/<account>/certificateProfiles/<profile>"
  ```
- **Identity validation** on the Trusted Signing account must be complete
  before the profile can sign. This is a one-time review by Microsoft with a
  lead time of roughly 1 to 20 business days; do it well ahead of the first
  release. Public-trust validation is currently limited to organizations in
  the US, Canada, EU, and UK.

## Notes

- The signature is RFC3161-timestamped (`http://timestamp.acs.microsoft.com`),
  so it stays valid after the signing certificate rotates.
- Authenticode lives in the PE, not the filename, so renaming the signed exe
  to its release name does not break the signature; the workflow verifies
  after building and would fail the run if signing silently no-op'd.
