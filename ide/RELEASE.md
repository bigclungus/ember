# Ember IDE distribution

## Download a build

Select a successful [Ember IDE run](https://github.com/bigclungus/ember/actions/workflows/ide.yml) and expand **Artifacts**. Choose `Ember-macos-arm64` for Apple silicon, `Ember-windows-x64` for Windows, or `Ember-linux-x64` for a [Linux ZIP and Arch package](LINUX.md). Extract the Actions archive. On macOS, unzip the enclosed application archive and move Ember.app to a writable Applications folder. On Windows, keep the portable executable in a writable folder.

The workflow builds and tests the locked Rust application in release mode. It embeds the [ember-std](https://github.com/Centronias/ember-std) reference from the revision checked out during the build. No Rust toolchain or JavaScript runtime installation is needed on the end user's computer. The Linux package is made from the same binary as the ZIP. CI installs it in a fresh Arch container and checks the desktop entry and executable version.

Each runner caches Cargo registry data and compiled dependencies from `ide/target` separately by platform, toolchain and Cargo inputs. A push lets the active run finish while keeping only the most recent pending run for the branch. Only successful builds populate the Cargo cache. The job summary reports exact cache hits. A new lockfile can still reuse unchanged dependencies from an older cache. The pnpm store is keyed by pnpm-lock.yaml. All runners run the native tests in release mode. Linux also exercises the GPUI test backend, avoiding duplicate GUI library builds on the Mac and Windows runners.

Actions runs for pushes to `native-ide` and `main`, pull requests, and manual builds. Those builds have ad hoc signatures on macOS and no Windows signing. macOS Gatekeeper or Windows SmartScreen may block them. Use a trusted signed release where required.

## Publish an update

1. Update the package version in `ide/Cargo.toml` and refresh `ide/Cargo.lock`. Use a stable three-part version higher than the previous release.
2. Review the build artifacts on all platforms. Verify workspace open and save, run and stop, stepping, and hardware output.
3. Tag that exact commit with `ide-v` followed by the package version, for example `ide-v0.2.0`. Push just that tag. Only a tag push publishes a [GitHub Release](https://github.com/bigclungus/ember/releases) with four application files and SHA256SUMS. All three builds must pass.
4. On an older installation, run **Check for updates** in the command palette, install the offered release, save your files and reopen Ember. Check the version again.

The updater checks GitHub at launch and on request. It chooses the highest newer stable IDE version available for the current architecture among the 50 most recent releases. Installation requires a click. It downloads over HTTPS and checks the exact size and SHA-256 against the [GitHub API release asset metadata](https://docs.github.com/en/rest/releases/releases). No workspace contents or credentials go to GitHub for update checks.

The release repository is the trust root. A checksum alone cannot protect against a compromised release publisher. Restrict rights to publish releases and create `ide-v*` tags. Enable [immutable releases](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases) where available. On macOS the updater also checks the bundle ID, version and signature. Developer ID builds require the same Apple signing team. A verified bundle replaces the old one atomically. Windows uses [self-replace](https://docs.rs/self-replace/) to update the running executable. Linux user installations atomically replace only the executable. Arch packages are verified, downloaded, then installed by the user through pacman. Reopen Ember manually to avoid interrupting unsaved work.

## Sign and notarize for macOS

An administrator can configure [Actions secrets](https://github.com/bigclungus/ember/settings/secrets/actions) before creating a release tag. Keep private keys and passwords out of Discord, issues, Git and logs.

| Secret | Value |
| --- | --- |
| `APPLE_P12_BASE64` | Base64 of the Developer ID Application identity exported as a password-protected .p12, including its private key |
| `APPLE_P12_PASSWORD` | Password for the export |
| `APPLE_ID` | Apple account for notarization |
| `APPLE_TEAM_ID` | Apple Developer team identifier |
| `APPLE_APP_PASSWORD` | App-specific password for notarytool |

The first two secrets enable Developer ID signing. Set the final three together for notarization and stapling. Use a Developer ID Application certificate for direct distribution. The workflow imports it into a temporary keychain on each tagged macOS build. Signing failures stop the release. With no signing material, the workflow uses an ad hoc signature. After the first Developer ID release, keep the same team configured for all future tags.

See [GitHub's signing instructions](https://docs.github.com/en/actions/how-tos/deploy/deploy-to-third-party-platforms/sign-xcode-applications) and [Apple's notarization guide](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow).
