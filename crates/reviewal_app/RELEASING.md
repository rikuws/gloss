# Releasing Reviewal

Releases are built, signed, notarized and published from your Mac; no CI job does it.

```sh
scripts/bundle-reviewal -i                       # build, sign, install /Applications/Reviewal.app
scripts/release-reviewal 0.2.0                   # the release's files, in target/reviewal/dist
SKIP_NOTARIZE=1 scripts/release-reviewal 0.2.0   # without sending anything to Apple
scripts/release-reviewal 0.2.0 --publish         # and tag HEAD v0.2.0, push the tag, publish
```

A release holds `Reviewal-<version>-<arch>.dmg`, its `.dSYM.zip`, the agent skills from
`cli/skills` as `reviewal-skills-<version>.tar.gz`, and `SHA256SUMS.txt`.

`bundle-reviewal` signs with your Developer ID certificate if you have one, else Apple
Development, else ad hoc (`REVIEWAL_SIGNING=adhoc` forces that). It picks the certificate by
its SHA-1, because two certificates with the same name make `codesign` refuse the name.

What goes in Reviewal.app:

| File | From |
| --- | --- |
| `Contents/MacOS/reviewal` | `cargo build --release -p reviewal_app --bin reviewal`, stripped |
| `Contents/Info.plist` | `crates/reviewal_app/resources/Info.plist`, with the version set |
| `Contents/Resources/AppIcon.icns` | `crates/reviewal_app/resources/AppIcon.icns`, drawn by `scripts/reviewal-icon.swift` |

It bundles no git (it uses the system's) and no `cli`. It has no entitlements, uploads
nothing and never checks for updates, so people install new releases from the DMG.

## One-time setup

1. A **Developer ID Application** certificate in your login keychain
   (`security find-identity -v -p codesigning` lists it).
2. A **notarytool profile** named `reviewal`: make an app-specific password at
   account.apple.com, then run
   `xcrun notarytool store-credentials reviewal --apple-id <your Apple ID> --team-id <your team>`.
3. **`gh` signed in** with access to this repository.

These scripts have not been run against this crate on a Mac yet.
