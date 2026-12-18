//! Gloss: a local-first, review-only workspace for agent-written code.
//!
//! An agent writes a walkthrough and notes anchored to the code (through the `gloss` CLI or
//! MCP server); this app shows them on the code, lets the reviewer ask their own agent about any
//! line, and keeps everything in the repository's `.git` directory.
//!
//! The app is built on GPUI alone. Nothing here talks to a network: git and the agent CLIs do,
//! with the user's own logins, exactly as they would in a terminal.

mod agent_run;
mod ask;
mod file_icon;
mod file_view;
mod git;
mod input;
mod intel;
mod keymap;
mod launch;
mod lsp;
mod markdown;
mod panel;
mod picker;
mod project_search;
mod review;
mod search_view;
mod settings;
mod state;
mod syntax;
mod theme;
mod tree;
mod ui;
mod workspace;

use futures::StreamExt as _;
use gpui::{
    actions, point, px, size, App, AppContext as _, Application, Bounds, TitlebarOptions,
    WindowBounds, WindowOptions,
};
use launch::Request;
use std::borrow::Cow;
use theme::Theme;
use workspace::Workspace;

actions!(gloss, [Quit, About, OpenSettings]);

const APP_NAME: &str = "Gloss";

fn fonts() -> Vec<Cow<'static, [u8]>> {
    macro_rules! font {
        ($name:literal) => {
            Cow::Borrowed(include_bytes!(concat!("../assets/fonts/", $name)).as_slice())
        };
    }
    vec![
        font!("Geist-Regular.ttf"),
        font!("Geist-Medium.ttf"),
        font!("Geist-SemiBold.ttf"),
        font!("Geist-Bold.ttf"),
        font!("Geist-Italic.ttf"),
        font!("GeistMono-Regular.ttf"),
        font!("GeistMono-Medium.ttf"),
        font!("GeistMono-SemiBold.ttf"),
        font!("GeistMono-Bold.ttf"),
        font!("GeistMono-Italic.ttf"),
        Cow::Borrowed(lucide_icons::LUCIDE_FONT_BYTES),
    ]
}

fn open_window(request: Request, cx: &mut App) {
    let bounds = match std::env::var("GLOSS_WINDOW_SIZE").ok().and_then(|v| {
        let (w, h) = v.split_once('x')?;
        Some(size(px(w.parse().ok()?), px(h.parse().ok()?)))
    }) {
        Some(size) => Bounds::centered(None, size, cx),
        None => Bounds::centered(None, size(px(1440.), px(900.)), cx),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: Some(point(px(12.), px(10.))),
        }),
        window_min_size: Some(size(px(720.), px(420.))),
        ..Default::default()
    };
    let result = cx.open_window(options, move |window, cx| {
        let theme = Theme::resolve(window.appearance(), settings::settings(cx));
        cx.set_global(theme);
        cx.new(|cx| Workspace::new(request, window, cx))
    });
    if let Err(err) = result {
        eprintln!("{APP_NAME} could not open a window: {err:#}");
    }
}

/// Make `new` the settings of every window: the theme (mode, fonts, code size) follows.
fn apply_settings(new: settings::Settings, cx: &mut App) {
    let theme = Theme::resolve(cx.window_appearance(), &new);
    cx.set_global(new);
    cx.set_global(theme);
    cx.refresh_windows();
}

/// Re-read the settings file whenever it changes on disk. The check is one `stat` a second,
/// off the main thread.
fn watch_settings(mut stamp: Option<(std::time::SystemTime, u64)>, cx: &mut App) {
    cx.spawn(async move |cx| loop {
        cx.background_executor()
            .timer(std::time::Duration::from_secs(1))
            .await;
        let (now, loaded) = cx
            .background_executor()
            .spawn(async move {
                let now = settings::stamp();
                (now, (now != stamp).then(settings::load))
            })
            .await;
        stamp = now;
        if let Some(loaded) = loaded {
            if cx.update(|cx| apply_settings(loaded, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
}

/// Open the settings file in the system's editor for it, creating it from the template first.
/// Gloss shows code but does not edit it, so the file opens elsewhere.
fn open_settings(cx: &mut App) {
    let write = cx
        .background_executor()
        .spawn(async { settings::ensure_file() });
    cx.spawn(async move |cx| match write.await {
        Ok(path) => {
            let _ = cx.update(|cx| cx.open_with_system(&path));
        }
        Err(err) => eprintln!("{APP_NAME} could not create its settings file: {err}"),
    })
    .detach();
}

/// Show `request` in the window that already has its repository, or in a new one.
fn handle_request(request: Request, cx: &mut App) {
    for handle in cx.windows() {
        let Some(handle) = handle.downcast::<Workspace>() else {
            continue;
        };
        let shown = handle
            .update(cx, |workspace, window, cx| {
                if !workspace.shows(&request, cx) {
                    return false;
                }
                workspace.open_request(request.clone(), window, cx);
                window.activate_window();
                true
            })
            .unwrap_or(false);
        if shown {
            cx.activate(true);
            return;
        }
    }
    open_window(request, cx);
    cx.activate(true);
}

fn main() {
    // `gloss [folder] [file[:line]]`: review the repository that contains the path (default:
    // the current folder). If Gloss is already running, it takes the request and this exits.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_default();
    match Request::option(&args) {
        None => {}
        Some("-h" | "--help") => {
            println!(
                "Usage: gloss [folder] [file[:line]]\n\n\
                 Opens {APP_NAME} on the git repository that contains the path (default: the \
                 current folder).\nIf {APP_NAME} is already running, it shows the request and \
                 this command returns.\n\n  -h, --help     show this\n  -V, --version  show \
                 the version"
            );
            return;
        }
        Some("-V" | "-v" | "--version") => {
            println!("{APP_NAME} {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some(other) => {
            eprintln!("{APP_NAME}: unknown option {other} (try --help)");
            std::process::exit(2);
        }
    }
    if let Some(stray) = Request::stray_argument(&args, &cwd) {
        eprintln!(
            "{APP_NAME}: no such file or folder: {stray}\n\
             This is the {APP_NAME} app. Its command-line tool (also called `gloss`) is the \
             one in cli/: see cli/README.md."
        );
        std::process::exit(2);
    }
    state::adopt_folders_from_old_name();
    let request = Request::parse(&args, &cwd);
    let primary = match launch::start(&request) {
        launch::Instance::Forwarded => return,
        launch::Instance::Primary(primary) => Some(primary),
        launch::Instance::Alone => None,
    };
    Application::new().run(move |cx: &mut App| {
        if let Err(err) = cx.text_system().add_fonts(fonts()) {
            eprintln!("{APP_NAME} could not load its fonts: {err:#}");
        }
        let stamp = settings::stamp();
        apply_settings(settings::load(), cx);
        watch_settings(stamp, cx);
        keymap::bind_keys(cx);
        cx.set_menus(keymap::menus());
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &About, _| {});
        cx.on_action(|_: &OpenSettings, cx| open_settings(cx));
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        open_window(request, cx);
        cx.activate(true);
        if let Some(primary) = primary {
            let socket = primary.socket();
            cx.on_app_quit(move |_| {
                socket.release();
                async {}
            })
            .detach();
            let mut requests = primary.requests;
            cx.spawn(async move |cx| {
                while let Some(request) = requests.next().await {
                    if cx.update(|cx| handle_request(request, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
    });
}
