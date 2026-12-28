# Ember IDE distribution

## Download a build

Download binaries directly from [GitHub Releases](https://github.com/bigclungus/ember/releases/latest). Choose the Apple silicon ZIP, the Windows executable, or the Linux tarball, DEB, RPM or Arch package. If the ZIP is still pending, the release notes link to a previous signed Mac build. Release assets do not require an Actions login.

For development builds, select a successful [Ember IDE run](https://github.com/bigclungus/ember/actions/workflows/ide.yml) and expand **Artifacts**. Choose `Ember-macos-arm64` for Apple silicon, `Ember-windows-x64` for Windows, or one [Linux artifact](LINUX.md) ending in `tar-gz`, `deb`, `rpm` or `arch`. Extract the Actions archive. On macOS, unzip the enclosed application archive and move Ember.app to a writable Applications folder. On Windows, keep the portable executable in a writable folder.

Browser-only changes skip the native workflow on pushes and pull requests. The path list in `.github/workflows/ide.yml` includes the shared shell, SDK, examples, schema and templates. Update it when adding native dependencies under `next/`, `web/` or `deploy/`. Tags and manual builds bypass the filter.

The workflow builds and tests the locked Rust application in release mode. It embeds the [ember-std](https://github.com/Centronias/ember-std) reference from the revision checked out during the build. No Rust toolchain or JavaScript runtime installation is needed on the end user's computer. The Linux runner compiles once and packages the same executable four ways. CI installs the DEB on Ubuntu and the other packages in Arch and Fedora containers. It validates the desktop entry, executable version and binary contents.

Each runner caches Cargo registry data and compiled dependencies from `ide/target` separately by platform, toolchain and Cargo inputs. Each platform has an independent build queue per branch and IDE version. A push lets the active build finish while keeping only the most recent pending build for that platform and version. Only successful builds populate the Cargo cache. The job summary reports exact cache hits. A new lockfile can still reuse unchanged dependencies from an older cache. The pnpm store is keyed by pnpm-lock.yaml. All runners run the native tests in release mode. Linux also exercises the GPUI test backend, avoiding duplicate GUI library builds on the Mac and Windows runners.

Pushes to `native-ide` and `main` in `bigclungus/ember` and version tags use Developer ID signing. Missing signing secrets or failed verification stop the macOS build. Pushes and manual builds on `main` and release tag pushes require notarization. CI staples the ticket and verifies the extracted ZIP with codesign, stapler and Gatekeeper. Pull requests, manual runs off main and forks receive an ad hoc signed preview without access to the certificate. macOS Gatekeeper may block previews without notarization. Windows binaries are unsigned.

### Upgrading older Mac builds

If Ember IDE 0.1.3 or earlier reports “Application signature mismatch”, quit Ember, [download the current Mac ZIP](https://github.com/bigclungus/ember/releases/latest/download/Ember-macos-arm64.zip), unzip it, and replace Ember.app in Applications. Your workspaces are stored separately. The installed updater needs this manual replacement once. From 0.1.4, release builds test the updater against an actual signed release, including rejection of the wrong version, bundle ID and signing team.

## Compiler updates

The desktop app embeds the compiler. Updating the standalone `emberc` command leaves the IDE unchanged. When a push to `main` changes `compiler/src`, `compiler/build.rs` or `compiler/Cargo.toml` since the last IDE version bump, the release workflow prepares a new IDE patch unless the push already includes an IDE bump covering those changes. The release notes show the compiler version.

The trusted source job commits the version, lockfiles and changelog to `main` using the Actions bot. All three platforms build that exact commit in the same workflow run. A concurrent push can reject the bot’s fast-forward. In that case check the newer main run. A retry reuses an existing version commit. Pull requests, forks, tags and manual runs never run this job.

## Publish an update

Before cutting a release, fetch the latest main branch and review changes since the last published IDE tag. For example, run `git log --oneline ide-v0.1.7..origin/main -- web deploy compiler asm src ide` with the previous tag. Include changes to the embedded compiler, SDK, peripherals, workspace formats and shared editor behavior in the release notes. Build and test the web and desktop clients from the same revision. Check for parallel web deployments before updating the relay or publishing the web build.

1. Update the version in `ide/Cargo.toml` and refresh `ide/Cargo.lock`. Use a stable three-part version higher than the previous release. Add a matching `## X.Y.Z` section in [CHANGELOG.md](CHANGELOG.md) with one `- ` bullet per change since the previous release. Preview the release with `python3 ide/packaging/release_notes.py X.Y.Z` (Python 3.11 or newer). CI reads versions from the locked packages and the web manifest.
2. Review all three builds before merging to `main`. Verify workspace open and save, run and stop, stepping and hardware output.
3. After Linux and Windows pass on `main`, CI creates a single `ide-vX.Y.Z` release with the Windows executable, four Linux packages, the installer and SHA256SUMS. The installer pins the version and four Linux checksums. The signed, notarized Apple silicon ZIP joins that same release after its upgrade test. CI verifies the tag points to the exact tested commit and updates SHA256SUMS using the published asset digests. Retries never replace published binaries. To release an explicit commit by hand, push a matching tag instead.
4. On an older installation, run **Check for updates** in the command palette, install the offered release, save your files and reopen Ember. Check the version again.

### Mac queue recovery

If GitHub cancels a Mac job before assigning a hosted runner, the retry workflow checks for the runner acquisition error and zero executed steps. It retries only that job and its dependents after 1, 4 and 10 minutes, stopping when execution starts. It runs for the first attempt of same-repository runs. Signing, build and test failures need investigation. If retries run out, open the original run and rerun just `macos-arm64`. For a failed upload, rerun `attach-mac` to finish the same release. Never bump the version or retarget the tag to retry.

### Update checks

The updater checks GitHub at launch and on request. It chooses the highest newer stable IDE version available for the current architecture among the 50 most recent releases. Installation requires a click. It downloads over HTTPS and checks the exact size and SHA-256 against the [GitHub API release asset metadata](https://docs.github.com/en/rest/releases/releases). No workspace contents or credentials go to GitHub for update checks.

The release repository is the trust root. A checksum alone cannot protect against a compromised release publisher. Restrict rights to publish releases and create `ide-v*` tags. Staged publication requires mutable releases until all assets arrive. [Immutable releases](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases) prevent attaching the Mac build after publication. On macOS the updater also checks the bundle ID, version and signature. Developer ID builds require the same Apple signing team. A verified bundle replaces the old one atomically. Windows uses [self-replace](https://docs.rs/self-replace/) to update the running executable. Linux user installations atomically replace only the executable. For system packages, polkit starts a non-graphical helper that independently checks the GitHub release and the package bytes before calling pacman, apt-get or dnf. Portable Linux releases through 0.1.5 look for a ZIP. Version 0.1.6 is available as both a ZIP and a tarball to carry those installations forward. Starting in 0.1.10 the user confirms **Save, update and restart**. Ember saves files, prepares the verified update in a helper and checks again for unsaved work. The helper waits for the editor to exit before installation. A canceled or failed installation reopens the previous editor. Older versions still require a manual restart.

## Sign and notarize for macOS

An administrator can configure [Actions secrets](https://github.com/bigclungus/ember/settings/secrets/actions) before pushing to a trusted branch or creating a release tag. Keep private keys and passwords out of Discord, issues, Git and logs.

| Secret | Value |
| --- | --- |
| `APPLE_P12_BASE64` | Base64 of the Developer ID Application identity exported as a password-protected .p12, including its private key |
| `APPLE_P12_PASSWORD` | Password for the export |
| `APPLE_ID` | Apple account for notarization |
| `APPLE_TEAM_ID` | Apple Developer team identifier |
| `APPLE_APP_PASSWORD` | App-specific password for notarytool |

The first two secrets enable Developer ID signing. Set the final three together for notarization and stapling. Use a Developer ID Application certificate for direct distribution. The workflow imports it into a temporary keychain and verifies the signature before packaging. Keep the same Apple team for future builds so existing installations can update. A missing or invalid notarization secret fails the main and release builds.

See [GitHub's signing instructions](https://docs.github.com/en/actions/how-tos/deploy/deploy-to-third-party-platforms/sign-xcode-applications) and [Apple's notarization guide](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow).

## Refresh launcher artwork

The source is the two-color flame in `web/ember.svg`. After editing it, regenerate the committed header PNG, macOS artwork, Windows ICO and Linux launcher SVG. Run from the repository root with Node and pnpm.

```sh
tools=$(mktemp -d)
pnpm --dir "$tools" add @resvg/resvg-js@2.6.2
NODE_PATH="$tools/node_modules" node ide/packaging/icons.cjs
```

The macOS packager uses `sips` and `iconutil` to build the app's icon set. Windows builds use the resource compiler in the Windows SDK. For a local MSVC build, use a Developer Command Prompt or set `GPUI_FXC_PATH` to the SDK's `fxc.exe`.
