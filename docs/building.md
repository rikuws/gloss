# Building and contributing

## What you need

- Rust, at the version in `rust-toolchain.toml` (rustup installs it on first build).
- Node 22.18 or newer, for `cli/`.
- `git` on your PATH. The app and the CLI both run it.

### macOS

Xcode's command-line tools. GPUI compiles Metal shaders, and recent Xcode versions ship the
Metal toolchain separately:

```sh
xcodebuild -downloadComponent MetalToolchain
```

### Linux

GPUI draws with Vulkan and talks to X11 or Wayland. On Debian or Ubuntu:

```sh
sudo apt-get install clang libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libxcb1-dev \
  libx11-xcb-dev libfontconfig1-dev libfreetype6-dev libasound2-dev libssl-dev libvulkan-dev \
  mesa-vulkan-drivers
```

CI does not build on Linux, so a Linux breakage shows up only when someone builds there.

### Windows

The app builds and its tests run in CI. Handing a second launch to a running instance needs a
Unix socket, so on Windows every launch opens its own instance.

## Build and run

```sh
(cd cli && npm ci && npm run build)
scripts/reviewal-demo-repo.sh /tmp/reviewal-demo-repo    # a scratch repository with a review
cargo run -p reviewal_app -- /tmp/reviewal-demo-repo
```

`reviewal [folder] [file[:line]]` opens the git repository that contains the path. To put the
command-line tool on your PATH, run `npm link` in `cli/`; `reviewal open` then finds the app in
`target/release`, `target/debug` or `/Applications`, or wherever `REVIEWAL_IDE` points.

## Checks

These are what CI runs, on macOS and Windows for Rust and on Linux for the CLI:

```sh
cargo fmt --all --check
scripts/check-line-budget.sh          # no Rust file over the line budget the script sets
scripts/check-upstream-references.sh  # GPUI's publisher is named only in THIRD_PARTY_NOTICES.md
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
(cd cli && npm run check)             # typecheck and every test
```

`LD_PERF_FACTOR=3 npm test` loosens the CLI's performance budgets on a slow machine.

## Looking at the app

Test with scratch repositories, never a real one. These environment variables set up a state
to look at or take a screenshot of:

| Variable | Effect |
| --- | --- |
| `REVIEWAL_DEMO_STEP=<n>` | Start on walkthrough step `n`. |
| `REVIEWAL_DEMO_ASK="<path>:<a>-<b>\|<question>"` | Open the Ask composer on those lines with the question typed. Add `REVIEWAL_DEMO_ASK_SUBMIT=1` to send it. |
| `REVIEWAL_AGENT=claude-code\|copilot-cli\|codex` | The agent Ask uses, over the settings file. |
| `REVIEWAL_THEME=night\|day` | The theme, over the settings file and the system. |
| `REVIEWAL_WINDOW_SIZE=<w>x<h>` | The window's size. |
| `REVIEWAL_SOCKET_DIR=<dir>` | Where the single-instance socket goes, so a test instance does not hand its launch to yours. |

Point `XDG_CONFIG_HOME` at a scratch folder to keep a test instance away from your own
settings, on macOS and Linux. `XDG_STATE_HOME` does the same for state (the panel width and
trusted folders) on Linux only: on macOS state is always
`~/Library/Application Support/Reviewal/state.json`, so a test instance there shares it with
yours unless you run it with `HOME` set to a scratch folder. On a Linux machine without a display, run under Xvfb with a
window manager (GPUI draws nothing without one).

## Conventions

- New behaviour that the CLI and the app share goes in both `cli/src` and
  `crates/reviewal_core`, with the vectors regenerated (in `cli/`:
  `node scripts/gen-vectors.ts > test/vectors/core-v1.json`). See `docs/architecture.md`.
- The app depends on GPUI as a library and takes no code from any editor. Don't copy any in.
- The app makes no network connection. Keep it that way; `cli/test/egress.test.ts` holds the CLI
  to the same rule.
- Third-party code and assets are listed in `THIRD_PARTY_NOTICES.md`. Add to it when you add a
  dependency that ships in the app.

Releases are built on a Mac: see `crates/reviewal_app/RELEASING.md`.
