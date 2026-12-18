# Releasing Gloss

Releases are built, signed, notarized and published from your Mac; no CI job does it.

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

## One-time setup

1. A **Developer ID Application** certificate in your login keychain
   (`security find-identity -v -p codesigning` lists it).
2. A **notarytool profile** named `gloss`: make an app-specific password at
   account.apple.com, then run
   `xcrun notarytool store-credentials gloss --apple-id <your Apple ID> --team-id <your team>`.
3. **`gh` signed in** with access to this repository.

These scripts have not been run against this crate on a Mac yet.
