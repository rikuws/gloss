//! Reviewal: a local-first, review-only workspace for agent-written code.
//!
//! An agent writes a walkthrough and notes anchored to the code (through the `reviewal` CLI or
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
    actions, point, px, size, App, AppContext as _, Application, Bounds, KeyBinding, Menu,
    MenuItem, NoAction, TitlebarOptions, WindowBounds, WindowOptions,
};
use launch::Request;
use std::borrow::Cow;
use theme::Theme;
use workspace::Workspace;

actions!(reviewal, [Quit, About, OpenSettings]);

const APP_NAME: &str = "Reviewal";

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

fn bind_keys(cx: &mut App) {
    use file_view as fv;
    use panel as p;
    use workspace as ws;
    cx.bind_keys([
        KeyBinding::new("alt-]", ws::NextStep, None),
        KeyBinding::new("alt-[", ws::PreviousStep, None),
        // ⌥[ and ⌥] type characters on many keyboard layouts: in a text field they stay typing.
        KeyBinding::new("alt-]", NoAction, Some("TextInput")),
        KeyBinding::new("alt-[", NoAction, Some("TextInput")),
        // The Ask composer and the find bar sit inside the file view. Its keys must not act
        // while one of them has focus: arrows move the caret, copy copies the draft, and ⌥A
        // and ⌥R (å and ® on a Mac keyboard) are typed.
        KeyBinding::new("alt-a", NoAction, Some("TextInput")),
        KeyBinding::new("alt-r", NoAction, Some("TextInput")),
        KeyBinding::new("up", NoAction, Some("TextInput")),
        KeyBinding::new("down", NoAction, Some("TextInput")),
        KeyBinding::new("shift-up", NoAction, Some("TextInput")),
        KeyBinding::new("shift-down", NoAction, Some("TextInput")),
        KeyBinding::new("secondary-c", NoAction, Some("TextInput")),
    ]);
    // The file view's cursor keys belong to a text field while one has the focus.
    cx.bind_keys(
        [
            "left",
            "right",
            "alt-left",
            "alt-right",
            "ctrl-left",
            "ctrl-right",
            "home",
            "end",
            "cmd-left",
            "cmd-right",
            "cmd-up",
            "cmd-down",
            "ctrl-home",
            "ctrl-end",
            "shift-left",
            "shift-right",
            "alt-shift-left",
            "alt-shift-right",
            "ctrl-shift-left",
            "ctrl-shift-right",
            "shift-home",
            "shift-end",
            "cmd-shift-left",
            "cmd-shift-right",
            "cmd-shift-up",
            "cmd-shift-down",
            "ctrl-shift-home",
            "ctrl-shift-end",
            "secondary-a",
        ]
        .map(|keys| KeyBinding::new(keys, NoAction, Some("TextInput"))),
    );
    cx.bind_keys([
        KeyBinding::new("alt-a", ws::AskAgent, Some("FileView")),
        KeyBinding::new("alt-r", ws::ResolveNoteAtCursor, Some("FileView")),
        KeyBinding::new("secondary-b", ws::ToggleReviewPanel, None),
        KeyBinding::new("secondary-o", ws::Open, None),
        KeyBinding::new("secondary-p", ws::FileFinder, None),
        KeyBinding::new("secondary-shift-p", ws::CommandPalette, None),
        KeyBinding::new("secondary-shift-f", ws::FindInProject, None),
        KeyBinding::new("secondary-w", ws::CloseTab, None),
        KeyBinding::new("ctrl-tab", ws::NextTab, None),
        KeyBinding::new("secondary-\\", ws::SplitRight, None),
        KeyBinding::new("secondary-k secondary-right", ws::NextPane, None),
        KeyBinding::new("secondary-k secondary-left", ws::PreviousPane, None),
        KeyBinding::new("ctrl-shift-tab", ws::PreviousTab, None),
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-,", OpenSettings, None),
        KeyBinding::new("up", p::SelectPrevious, Some("ReviewPanel")),
        KeyBinding::new("down", p::SelectNext, Some("ReviewPanel")),
        KeyBinding::new("home", p::SelectFirst, Some("ReviewPanel")),
        KeyBinding::new("end", p::SelectLast, Some("ReviewPanel")),
        KeyBinding::new("enter", p::Confirm, Some("ReviewPanel")),
        KeyBinding::new("space", p::Confirm, Some("ReviewPanel")),
        KeyBinding::new("left", p::Collapse, Some("ReviewPanel")),
        KeyBinding::new("right", p::Expand, Some("ReviewPanel")),
        KeyBinding::new("f", p::ToggleAllFiles, Some("ReviewPanel")),
        KeyBinding::new("up", fv::MoveUp, Some("FileView")),
        KeyBinding::new("down", fv::MoveDown, Some("FileView")),
        KeyBinding::new("shift-up", fv::SelectUp, Some("FileView")),
        KeyBinding::new("shift-down", fv::SelectDown, Some("FileView")),
        KeyBinding::new("secondary-c", fv::Copy, Some("FileView")),
        KeyBinding::new("left", fv::MoveLeft, Some("FileView")),
        KeyBinding::new("right", fv::MoveRight, Some("FileView")),
        KeyBinding::new("alt-left", fv::MoveWordLeft, Some("FileView")),
        KeyBinding::new("alt-right", fv::MoveWordRight, Some("FileView")),
        KeyBinding::new("ctrl-left", fv::MoveWordLeft, Some("FileView")),
        KeyBinding::new("ctrl-right", fv::MoveWordRight, Some("FileView")),
        KeyBinding::new("home", fv::MoveToLineStart, Some("FileView")),
        KeyBinding::new("end", fv::MoveToLineEnd, Some("FileView")),
        KeyBinding::new("cmd-left", fv::MoveToLineStart, Some("FileView")),
        KeyBinding::new("cmd-right", fv::MoveToLineEnd, Some("FileView")),
        KeyBinding::new("cmd-up", fv::MoveToStart, Some("FileView")),
        KeyBinding::new("cmd-down", fv::MoveToEnd, Some("FileView")),
        KeyBinding::new("ctrl-home", fv::MoveToStart, Some("FileView")),
        KeyBinding::new("ctrl-end", fv::MoveToEnd, Some("FileView")),
        KeyBinding::new("shift-left", fv::SelectLeft, Some("FileView")),
        KeyBinding::new("shift-right", fv::SelectRight, Some("FileView")),
        KeyBinding::new("alt-shift-left", fv::SelectWordLeft, Some("FileView")),
        KeyBinding::new("alt-shift-right", fv::SelectWordRight, Some("FileView")),
        KeyBinding::new("ctrl-shift-left", fv::SelectWordLeft, Some("FileView")),
        KeyBinding::new("ctrl-shift-right", fv::SelectWordRight, Some("FileView")),
        KeyBinding::new("shift-home", fv::SelectToLineStart, Some("FileView")),
        KeyBinding::new("shift-end", fv::SelectToLineEnd, Some("FileView")),
        KeyBinding::new("cmd-shift-left", fv::SelectToLineStart, Some("FileView")),
        KeyBinding::new("cmd-shift-right", fv::SelectToLineEnd, Some("FileView")),
        KeyBinding::new("cmd-shift-up", fv::SelectToStart, Some("FileView")),
        KeyBinding::new("cmd-shift-down", fv::SelectToEnd, Some("FileView")),
        KeyBinding::new("ctrl-shift-home", fv::SelectToStart, Some("FileView")),
        KeyBinding::new("ctrl-shift-end", fv::SelectToEnd, Some("FileView")),
        KeyBinding::new("secondary-a", fv::SelectAll, Some("FileView")),
        KeyBinding::new("secondary-f", fv::Find, Some("FileView")),
        KeyBinding::new("f12", fv::GoToDefinition, Some("FileView")),
        KeyBinding::new("shift-f12", fv::FindReferences, Some("FileView")),
        KeyBinding::new("alt-shift-f12", fv::FindReferences, Some("FileView")),
    ]);
}

/// Review-only menus: open and close, copy, the panel, and the keys that move a review along.
fn menus() -> Vec<Menu> {
    use workspace as ws;
    vec![
        Menu {
            name: APP_NAME.into(),
            items: vec![
                MenuItem::action("About Reviewal", About),
                MenuItem::separator(),
                MenuItem::action("Settings…", OpenSettings),
                MenuItem::separator(),
                MenuItem::action("Quit Reviewal", Quit),
            ],
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("Open…", ws::Open),
                MenuItem::separator(),
                MenuItem::action("Split Right", ws::SplitRight),
                MenuItem::action("Split Down", ws::SplitDown),
                MenuItem::action("Close Tab", ws::CloseTab),
            ],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::action("Copy", file_view::Copy),
                MenuItem::action("Copy Path", file_view::CopyPath),
                MenuItem::action("Copy Permalink to Line", file_view::CopyPermalink),
                MenuItem::separator(),
                MenuItem::action("Find in File", file_view::Find),
                MenuItem::action("Find in Project…", ws::FindInProject),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![MenuItem::action("Review Panel", ws::ToggleReviewPanel)],
        },
        Menu {
            name: "Go".into(),
            items: vec![
                MenuItem::action("Go to File…", ws::FileFinder),
                MenuItem::action("Go to Definition", file_view::GoToDefinition),
                MenuItem::action("Find All References", file_view::FindReferences),
                MenuItem::action("Show Problems", ws::ShowProblems),
                MenuItem::action("File History", ws::FileHistory),
                MenuItem::separator(),
                MenuItem::action("Next Tab", ws::NextTab),
                MenuItem::action("Previous Tab", ws::PreviousTab),
            ],
        },
        Menu {
            name: "Review".into(),
            items: vec![
                MenuItem::action("Review Panel", ws::ToggleReviewPanel),
                MenuItem::action("Command Palette…", ws::CommandPalette),
                MenuItem::separator(),
                MenuItem::action("Next Step", ws::NextStep),
                MenuItem::action("Previous Step", ws::PreviousStep),
                MenuItem::separator(),
                MenuItem::action("Ask Agent About Selection", ws::AskAgent),
                MenuItem::action("Resolve Note at Cursor", ws::ResolveNoteAtCursor),
            ],
        },
        Menu {
            name: "Window".into(),
            items: vec![
                MenuItem::action("Minimize", ws::Minimize),
                MenuItem::action("Zoom", ws::Zoom),
            ],
        },
        Menu {
            name: "Help".into(),
            items: vec![
                MenuItem::action("Command Palette…", ws::CommandPalette),
                MenuItem::action("Settings…", OpenSettings),
            ],
        },
    ]
}

fn open_window(request: Request, cx: &mut App) {
    let bounds = match std::env::var("REVIEWAL_WINDOW_SIZE").ok().and_then(|v| {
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
/// Reviewal shows code but does not edit it, so the file opens elsewhere.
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
    // `reviewal [folder] [file[:line]]`: review the repository that contains the path (default:
    // the current folder). If Reviewal is already running, it takes the request and this exits.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_default();
    match Request::option(&args) {
        None => {}
        Some("-h" | "--help") => {
            println!(
                "Usage: reviewal [folder] [file[:line]]\n\n\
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
             This is the {APP_NAME} app. Its command-line tool (also called `reviewal`) is the \
             one in cli/: see cli/README.md."
        );
        std::process::exit(2);
    }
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
        bind_keys(cx);
        cx.set_menus(menus());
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
