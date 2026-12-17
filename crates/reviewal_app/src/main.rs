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
mod file_view;
mod git;
mod input;
mod launch;
mod markdown;
mod panel;
mod picker;
mod review;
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

actions!(reviewal, [Quit, About]);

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
        KeyBinding::new("alt-a", ws::AskAgent, Some("FileView")),
        KeyBinding::new("alt-r", ws::ResolveNoteAtCursor, Some("FileView")),
        KeyBinding::new("secondary-b", ws::ToggleReviewPanel, None),
        KeyBinding::new("secondary-o", ws::Open, None),
        KeyBinding::new("secondary-p", ws::FileFinder, None),
        KeyBinding::new("secondary-shift-p", ws::CommandPalette, None),
        KeyBinding::new("secondary-w", ws::CloseTab, None),
        KeyBinding::new("ctrl-tab", ws::NextTab, None),
        KeyBinding::new("ctrl-shift-tab", ws::PreviousTab, None),
        KeyBinding::new("secondary-q", Quit, None),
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
        KeyBinding::new("secondary-f", fv::Find, Some("FileView")),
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
                MenuItem::action("Quit Reviewal", Quit),
            ],
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("Open…", ws::Open),
                MenuItem::separator(),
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
        cx.set_global(Theme::for_appearance(window.appearance()));
        cx.new(|cx| Workspace::new(request, window, cx))
    });
    if let Err(err) = result {
        eprintln!("{APP_NAME} could not open a window: {err:#}");
    }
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
        cx.set_global(Theme::night());
        bind_keys(cx);
        cx.set_menus(menus());
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &About, _| {});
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
                let _ = std::fs::remove_file(&socket);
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
