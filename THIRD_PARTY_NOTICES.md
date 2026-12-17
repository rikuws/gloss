# Third-Party Notices

Reviewal depends on third-party open source software. The projects below remain owned by
their authors and are used under their published licences. `Cargo.lock` and
`cli/package-lock.json` list every dependency and version.

## Bundled in the app

- **Geist and Geist Mono** (fonts), by Vercel: SIL Open Font License 1.1. The licence texts
  are in `crates/reviewal_app/assets/fonts/OFL.txt` and `OFL-mono.txt`.
- **Lucide** (icon font, through the `lucide-icons` crate): ISC, with parts under MIT.

## Linked libraries

- **GPUI** (`gpui`), by Zed Industries: Apache-2.0. Used as a library; none of its source is
  in this repository.
- **giallo** (syntax highlighting with TextMate grammars): EUPL-1.2. The grammars and themes
  it ships keep their own licences.
- **pulldown-cmark**: MIT.
- **regex**, **futures**, **anyhow**, **log**, **serde_json**, **tempfile**: MIT or Apache-2.0.
