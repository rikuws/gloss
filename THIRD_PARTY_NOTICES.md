# Third-Party Notices

Reviewal depends on third-party open source software. The projects below remain owned by
their authors and are used under their published licences. `Cargo.lock` and
`cli/package-lock.json` list every dependency and version.

## Bundled in the app

- **Geist and Geist Mono** (fonts), by Vercel: SIL Open Font License 1.1. The licence texts
  are in `crates/reviewal_app/assets/fonts/OFL.txt` and `OFL-mono.txt`.
- **Lucide** (icon font, through the `lucide-icons` crate): ISC, with parts under MIT.

## Linked libraries

- **GPUI** (`gpui` 0.2), by Zed Industries: Apache-2.0. Used as a library from crates.io; none
  of its source is in this repository. See "GPUI and the crates it brings" below.
- **giallo** (syntax highlighting with TextMate grammars): EUPL-1.2. The grammars and themes
  it ships keep their own licences.
- **pulldown-cmark**: MIT.
- **regex**, **futures**, **anyhow**, **log**, **serde_json**, **tempfile**: MIT or Apache-2.0.

## GPUI and the crates it brings

GPUI is the UI framework the app is drawn with, and it is the only thing in this repository
that comes from Zed Industries. It is a dependency, not a fork: `crates/reviewal_app` asks for
`gpui` and nothing else of theirs, and no file here is copied or adapted from their editor.
This file and the two files of the check below are the only places the name appears.

`gpui` cannot be built without a set of support crates from the same publisher. None of them
is optional in `gpui` 0.2 on the platforms we build for, so they stay for as long as GPUI does:

| Crate | Licence | Why GPUI needs it |
|---|---|---|
| `gpui-macros`, `gpui_derive_refineable`, `gpui_util_macros` | Apache-2.0 | Derive and attribute macros. |
| `gpui_collections`, `gpui_sum_tree`, `gpui_refineable`, `gpui_util`, `gpui_perf`, `gpui_semantic_version` | Apache-2.0 | Data structures, style refinement and helpers. |
| `gpui_http_client` | Apache-2.0 | Part of GPUI's app context (it loads images from URLs). Reviewal gives it no client and makes no requests through it. |
| `gpui_media` | Apache-2.0 | macOS only: CoreMedia and CoreVideo bindings. |
| `zed-font-kit` | MIT or Apache-2.0 | Their release of `font-kit`: font loading on macOS and Linux. |
| `zed-xim` | MIT | Their release of `xim`: input methods on X11. |
| `zed-reqwest`, `zed-async-tar` | MIT or Apache-2.0 | Their releases of `reqwest` and `async-tar`, pulled in by `gpui_http_client`. |
| `zed-scap` | MIT | Listed in `Cargo.lock` only. It belongs to GPUI's screen-capture feature, which is off, so it is never compiled. |

All of these are permissive licences that sit under MIT without conditions on our own code.
`gpui` 0.3 was published on 2026-12-09 and moves some of these crates around; it has not been
tried here yet.

`scripts/check-upstream-references.sh` runs in CI and fails when the name shows up anywhere else in
the repository, or when `Cargo.lock` gains a crate from that publisher that is not in
`scripts/upstream-crates-allowlist.txt`.
