//! The pickers that open over the workspace: the file finder and the command palette, and
//! what happens when any picker confirms or is dismissed.

use super::*;

/// The commands the palette offers, with the key that already runs each one.
fn commands() -> Vec<(&'static str, String, Box<dyn Action>)> {
    use crate::file_view as fv;
    let cmd = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl-"
    };
    let key = |k: &str| format!("{cmd}{k}");
    let plain = |k: &str| k.to_string();
    let command = |label, key, action: Box<dyn Action>| (label, key, action);
    vec![
        command("review: next step", plain("⌥]"), Box::new(NextStep)),
        command("review: previous step", plain("⌥["), Box::new(PreviousStep)),
        command(
            "review: ask agent about selection",
            plain("⌥A"),
            Box::new(AskAgent),
        ),
        command(
            "review: resolve note at cursor",
            plain("⌥R"),
            Box::new(ResolveNoteAtCursor),
        ),
        command(
            "review panel: toggle",
            key("B"),
            Box::new(ToggleReviewPanel),
        ),
        command("file finder: toggle", key("P"), Box::new(FileFinder)),
        command("editor: find in file", key("F"), Box::new(fv::Find)),
        command(
            "search: find in project",
            key("Shift-F"),
            Box::new(FindInProject),
        ),
        command("editor: select all", key("A"), Box::new(fv::SelectAll)),
        command(
            "editor: go to definition",
            plain("F12"),
            Box::new(fv::GoToDefinition),
        ),
        command(
            "editor: find all references",
            plain("Shift-F12"),
            Box::new(fv::FindReferences),
        ),
        command(
            "diagnostics: show problems",
            plain(""),
            Box::new(ShowProblems),
        ),
        command("workspace: trust folder", plain(""), Box::new(TrustFolder)),
        command("git: file history", plain(""), Box::new(FileHistory)),
        command("editor: copy", key("C"), Box::new(fv::Copy)),
        command("editor: copy path", plain(""), Box::new(fv::CopyPath)),
        command(
            "editor: copy permalink to line",
            plain(""),
            Box::new(fv::CopyPermalink),
        ),
        command(
            "editor: reveal in file manager",
            plain(""),
            Box::new(fv::RevealInFileManager),
        ),
        command("workspace: open folder", key("O"), Box::new(Open)),
        command("pane: close tab", key("W"), Box::new(CloseTab)),
        command("pane: next tab", plain("Ctrl-Tab"), Box::new(NextTab)),
        command("pane: split right", key("\\"), Box::new(SplitRight)),
        command("pane: split down", plain(""), Box::new(SplitDown)),
        command("pane: activate next pane", plain(""), Box::new(NextPane)),
        command(
            "pane: activate previous pane",
            plain(""),
            Box::new(PreviousPane),
        ),
        command(
            "pane: previous tab",
            plain("Ctrl-Shift-Tab"),
            Box::new(PreviousTab),
        ),
        command(
            "reviewal: open settings",
            key(","),
            Box::new(crate::OpenSettings),
        ),
        command("reviewal: quit", key("Q"), Box::new(crate::Quit)),
    ]
}

impl Workspace {
    pub(super) fn open_modal(
        &mut self,
        kind: ModalKind,
        placeholder: &'static str,
        items: Vec<PickerItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A picker opened over another one returns to where the first came from.
        let previous_focus = match self.modal.take() {
            Some(modal) => modal.previous_focus,
            None => window.focused(cx),
        };
        let picker = cx.new(|cx| Picker::new(placeholder, items, window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            |this, _, event: &PickerEvent, window, cx| {
                let Some(modal) = this.modal.take() else {
                    return;
                };
                window.focus(modal.previous_focus.as_ref().unwrap_or(&this.focus));
                if let PickerEvent::Confirm(ix) = event {
                    match modal.kind {
                        ModalKind::Files(files) => {
                            if let Some(path) = files.get(*ix) {
                                this.open_file(path, None, false, window, cx);
                            }
                        }
                        ModalKind::Commands(mut actions) => {
                            if *ix < actions.len() {
                                window.dispatch_action(actions.swap_remove(*ix), cx);
                            }
                        }
                        ModalKind::Commits(commits) => {
                            if let Some((sha, link)) = commits.get(*ix) {
                                this.open_commit(sha, link.as_deref(), cx);
                            }
                        }
                        ModalKind::Search(hits) => {
                            let hit = hits.borrow().get(*ix).cloned();
                            if let Some(hit) = hit {
                                this.open_file(&hit.path, Some(hit.line), false, window, cx);
                            }
                        }
                    }
                }
                cx.notify();
            },
        );
        window.focus(&picker.focus_handle(cx));
        self.modal = Some(Modal {
            picker,
            kind,
            previous_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(super) fn toggle_file_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = &self.review else { return };
        let files = review.read(cx).all_files.to_vec();
        let items = files
            .iter()
            .map(|path| {
                let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                PickerItem {
                    label: name.to_string().into(),
                    detail: dir.to_string().into(),
                    key: "".into(),
                }
            })
            .collect();
        self.open_modal(ModalKind::Files(files), "Go to file", items, window, cx);
    }

    pub(super) fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (items, actions) = commands()
            .into_iter()
            .map(|(label, key, action)| {
                let item = PickerItem {
                    label: label.into(),
                    detail: "".into(),
                    key: key.into(),
                };
                (item, action)
            })
            .unzip();
        self.open_modal(
            ModalKind::Commands(actions),
            "Run a command",
            items,
            window,
            cx,
        );
    }
}
