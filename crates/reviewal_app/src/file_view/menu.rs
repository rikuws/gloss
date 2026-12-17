//! The right-click menu on a line, and what its items do.

use super::*;

/// A web link to `path` at `sha` for the usual hosts, from a git remote URL.
pub(super) fn permalink(
    remote: &str,
    sha: &str,
    path: &str,
    start: u32,
    end: u32,
) -> Option<String> {
    let remote = remote.trim().trim_end_matches(".git");
    let (host, repo) = if let Some(rest) = remote.strip_prefix("git@") {
        rest.split_once(':')?
    } else {
        let rest = remote.split_once("://")?.1;
        let rest = rest.rsplit_once('@').map(|(_, r)| r).unwrap_or(rest);
        rest.split_once('/')?
    };
    let lines = if start == end {
        format!("L{start}")
    } else {
        format!("L{start}-L{end}")
    };
    Some(format!("https://{host}/{repo}/blob/{sha}/{path}#{lines}"))
}

impl FileView {
    pub(super) fn copy_path(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.path.clone()));
    }

    pub(super) fn copy_permalink(&mut self, cx: &mut Context<Self>) {
        let Some((start, end)) = self.selected_lines() else {
            return;
        };
        let root = self.review.read(cx).root.clone();
        let path = self.path.clone();
        // git runs off the main thread; the clipboard is written when it answers.
        cx.spawn(async move |_, cx| {
            let link = cx
                .background_executor()
                .spawn(async move {
                    let remote = git::git(&root, &["remote", "get-url", "origin"])?;
                    let sha = git::git(&root, &["rev-parse", "HEAD"])?;
                    permalink(&remote, &sha, &path, start, end)
                })
                .await;
            match link {
                Some(link) => cx
                    .update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(link)))
                    .ok(),
                None => {
                    log::warn!("no origin remote to build a permalink from");
                    None
                }
            };
        })
        .detach();
    }

    pub(super) fn reveal(&mut self, cx: &mut Context<Self>) {
        let path = self.review.read(cx).root.join(&self.path);
        cx.reveal_path(&path);
    }

    /// What a reviewer does with code: ask, copy, find it elsewhere. No editing commands.
    pub(super) fn render_menu(
        &self,
        position: Point<Pixels>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let multi = self.selected_lines().is_some_and(|(a, b)| a != b);
        let agent = ask::preferred(&self.review.read(cx).state, settings(cx).agent.as_deref());
        let hover = t.hover;
        let item = |id: &'static str, text: String, key: Option<&'static str>| {
            h_flex()
                .id(id)
                .h(px(26.))
                .px(px(8.))
                .gap(px(16.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover))
                .child(small(text).text_size(px(13.)))
                .child(div().flex_1())
                .children(key.map(|k| readout(k, cx)))
        };
        let separator = || div().h(px(1.)).my(px(4.)).bg(t.border_variant);
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.menu = None;
            cx.notify();
        };
        let mut menu = v_flex()
            .id("line-menu")
            .occlude()
            .min_w(px(240.))
            .p(px(4.))
            .rounded(px(8.))
            .bg(t.elevated)
            .border_1()
            .border_color(t.border)
            .shadow_lg()
            .text_color(t.text)
            .font_family(t.ui_font.clone())
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| close(this, cx)));
        if let Some(agent) = agent {
            let what = if multi { "Selection" } else { "This Line" };
            menu = menu
                .child(
                    item(
                        "menu-ask",
                        format!("Ask {} About {what}", agent.kind.label()),
                        Some("⌥A"),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        close(this, cx);
                        this.ask_about_selection(window, cx);
                    })),
                )
                .child(separator());
        }
        if self.has_intel(cx) {
            menu = menu
                .child(
                    item("menu-definition", "Go to Definition".into(), Some("F12")).on_click(
                        cx.listener(move |this, _, _, cx| {
                            close(this, cx);
                            this.go_to_definition(cx);
                        }),
                    ),
                )
                .child(
                    item(
                        "menu-references",
                        "Find All References".into(),
                        Some("⇧F12"),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        close(this, cx);
                        this.find_references(cx);
                    })),
                )
                .child(separator());
        }
        let menu = menu
            .child(
                item(
                    "menu-copy",
                    "Copy".into(),
                    Some(if cfg!(target_os = "macos") {
                        "⌘C"
                    } else {
                        "Ctrl-C"
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    this.copy(cx);
                })),
            )
            .child(
                item("menu-copy-path", "Copy Path".into(), None).on_click(cx.listener(
                    move |this, _, _, cx| {
                        close(this, cx);
                        this.copy_path(cx);
                    },
                )),
            )
            .child(
                item("menu-permalink", "Copy Permalink to Line".into(), None).on_click(
                    cx.listener(move |this, _, _, cx| {
                        close(this, cx);
                        this.copy_permalink(cx);
                    }),
                ),
            )
            .child(separator())
            .child(
                item(
                    "menu-find",
                    "Find in File".into(),
                    Some(if cfg!(target_os = "macos") {
                        "⌘F"
                    } else {
                        "Ctrl-F"
                    }),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    close(this, cx);
                    this.open_find(window, cx);
                })),
            )
            .child(
                item("menu-history", "File History".into(), None).on_click(cx.listener(
                    move |this, _, window, cx| {
                        close(this, cx);
                        window.dispatch_action(Box::new(crate::workspace::FileHistory), cx);
                    },
                )),
            )
            .child(
                item(
                    "menu-reveal",
                    if cfg!(target_os = "macos") {
                        "Reveal in Finder".into()
                    } else {
                        "Reveal in File Manager".into()
                    },
                    None,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    this.reveal(cx);
                })),
            );
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.))
                .child(menu),
        )
        .with_priority(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permalinks_cover_ssh_and_https_remotes() {
        let want = Some("https://github.com/acme/app/blob/abc/src/a.ts#L3-L5".to_string());
        assert_eq!(
            permalink("git@github.com:acme/app.git", "abc", "src/a.ts", 3, 5),
            want
        );
        assert_eq!(
            permalink("https://github.com/acme/app.git\n", "abc", "src/a.ts", 3, 5),
            want
        );
        assert_eq!(
            permalink("https://user@github.com/acme/app", "abc", "a.ts", 7, 7),
            Some("https://github.com/acme/app/blob/abc/a.ts#L7".to_string())
        );
        assert_eq!(permalink("/local/path", "abc", "a.ts", 1, 1), None);
    }
}
