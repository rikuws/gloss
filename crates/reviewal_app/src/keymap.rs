//! The keys and the menu bar: every binding the app has, in one place.

use crate::{About, OpenSettings, Quit, APP_NAME};
use gpui::{App, KeyBinding, Menu, MenuItem, NoAction};

pub fn bind_keys(cx: &mut App) {
    use crate::file_view as fv;
    use crate::panel as p;
    use crate::workspace as ws;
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
pub fn menus() -> Vec<Menu> {
    use crate::file_view as fv;
    use crate::workspace as ws;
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
                MenuItem::action("Copy", fv::Copy),
                MenuItem::action("Copy Path", fv::CopyPath),
                MenuItem::action("Copy Permalink to Line", fv::CopyPermalink),
                MenuItem::separator(),
                MenuItem::action("Find in File", fv::Find),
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
                MenuItem::action("Go to Definition", fv::GoToDefinition),
                MenuItem::action("Find All References", fv::FindReferences),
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
