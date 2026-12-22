# Releasing Gloss

GitHub Actions builds, signs, notarizes and publishes releases
(`.github/workflows/release.yml`). The same scripts do it from your Mac.

## Releasing from GitHub

1. Set `version` under `[workspace.package]` in `Cargo.toml` to the new version, and merge
   that to `main`. The workflow refuses a release whose version isn't the one in `Cargo.toml`.
   Versions carry on from the tags already in the repository (the last one before Gloss was
   `v0.12.1`), so the first Gloss release is 0.13.0 or later.
2. Start the release, either way:
   - Actions → Release → Run workflow, on `main`, with the version. The release creates the
     tag `v<version>`.
   - Or push the tag yourself: `git tag -a v0.13.0 -m "Gloss 0.13.0" && git push origin v0.13.0`.

The macOS job runs `scripts/release-gloss <version>` with the Developer ID certificate and
notarizes with Apple; a second job publishes the files as the release `v<version>`, marked
latest, with generated notes. If a release fails after the tag exists, fix it and run the
workflow again from the failed run (Re-run jobs).

The workflow reads these repository secrets, the ones the releases up to `v0.12.1` used:

| Secret | What it is |
| --- | --- |
| `REMISS_DEVELOPER_ID_CERTIFICATE_BASE64` | The Developer ID Application certificate and key, a `.p12` in base64 |
| `REMISS_DEVELOPER_ID_CERTIFICATE_PASSWORD` | That `.p12`'s password |
| `REMISS_APPLE_ID` | The Apple ID that notarizes |
| `REMISS_APPLE_APP_SPECIFIC_PASSWORD` | An app-specific password for it, from account.apple.com |
| `REMISS_APPLE_TEAM_ID` | The team the certificate belongs to |

A pull request that changes the release scripts, the workflow or the app's resources gets a
dry run: the same build, signed ad hoc and not notarized, kept as the run's `gloss-macos`
artifact and never published.

## Releasing from your Mac

```sh
scripts/bundle-gloss -i                       # build, sign, install /Applications/Gloss.app
scripts/release-gloss 0.2.0                   # the release's files, in target/gloss/dist
SKIP_NOTARIZE=1 scripts/release-gloss 0.2.0   # without sending anything to Apple
scripts/release-gloss 0.2.0 --publish         # and tag HEAD v0.2.0, push the tag, publish
```

A release holds `Gloss-<version>-<arch>.dmg`, its `.dSYM.zip`, the agent skills from
`cli/skills` as `gloss-skills-<version>.tar.gz`, and `SHA256SUMS.txt`.

`bundle-gloss` signs with your Developer ID certificate if you have one, else Apple
Development, else ad hoc (`GLOSS_SIGNING=adhoc` forces that). It picks the certificate by
its SHA-1, because two certificates with the same name make `codesign` refuse the name.

What goes in Gloss.app:

| File | From |
| --- | --- |
| `Contents/MacOS/gloss` | `cargo build --release -p gloss_app --bin gloss`, stripped |
| `Contents/Info.plist` | `crates/gloss_app/resources/Info.plist`, with the version set |
| `Contents/Resources/AppIcon.icns` | `crates/gloss_app/resources/AppIcon.icns`, drawn by `scripts/gloss-icon.swift` |

It bundles no git (it uses the system's) and no `cli`. It has no entitlements, uploads
nothing and never checks for updates, so people install new releases from the DMG.

## One-time setup on your Mac

1. A **Developer ID Application** certificate in your login keychain
   (`security find-identity -v -p codesigning` lists it).
2. A **notarytool profile** named `gloss`: make an app-specific password at
   account.apple.com, then run
   `xcrun notarytool store-credentials gloss --apple-id <your Apple ID> --team-id <your team>`.
3. **`gh` signed in** with access to this repository.

`scripts/release-gloss --publish` has not been run from a Mac yet.
