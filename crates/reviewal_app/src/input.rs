//! The text field behind the Ask composer, the find bar and the pickers.
//!
//! Enter submits, Shift-Enter starts a new line (or, in a single-line field, is reported),
//! Esc cancels. Text can be selected with the mouse or with Shift, long lines wrap, and input
//! methods compose in place.

use crate::theme::theme;
use gpui::prelude::*;
use gpui::{
    canvas, div, fill, point, px, size, App, Bounds, ClipboardItem, Context, ElementInputHandler,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Point, SharedString, StyledText, TextLayout, TextRun,
    UTF16Selection, UnderlineStyle, Window,
};
use std::ops::Range;

mod model;

use model::Model;

const LINE_HEIGHT: f32 = 20.;

/// What a text input tells its owner.
pub enum InputEvent {
    Submit,
    /// Shift-Enter in a single-line input (e.g. "previous match").
    SubmitBack,
    Cancel,
    Changed,
}

/// A text field: single-line or wrapping, with selection and input-method composition.
pub struct TextInput {
    model: Model,
    placeholder: SharedString,
    /// Single-line inputs never take a newline: Shift-Enter is reported instead.
    single_line: bool,
    focus: FocusHandle,
    /// The text as it was last painted: where each character is, for the mouse, for Up and
    /// Down across wrapped lines, and for the input method's candidate window.
    layout: Option<TextLayout>,
    dragging: bool,
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            model: Model::default(),
            placeholder: placeholder.into(),
            single_line: false,
            focus: cx.focus_handle(),
            layout: None,
            dragging: false,
        }
    }

    pub fn single_line(mut self) -> Self {
        self.single_line = true;
        self
    }

    pub fn text(&self) -> &str {
        self.model.text()
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.model.set_text(text.into());
        cx.notify();
    }

    /// What may go into the field: no control characters, and no line breaks in a
    /// single-line field.
    fn clean(&self, text: &str) -> String {
        text.replace("\r\n", "\n")
            .chars()
            .filter_map(|ch| match ch {
                '\n' | '\r' if self.single_line => Some(' '),
                '\n' => Some('\n'),
                ch if ch.is_control() => None,
                ch => Some(ch),
            })
            .collect()
    }

    fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = self.clean(text);
        if text.is_empty() && self.model.selection().is_empty() {
            return;
        }
        self.model.replace(None, &text);
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    /// The character under `position`, from the painted text.
    fn offset_at(&self, position: Point<Pixels>) -> usize {
        if self.model.text().is_empty() {
            return 0;
        }
        match self.layout.as_ref().map(|l| l.index_for_position(position)) {
            Some(Ok(at)) | Some(Err(at)) => self.model.floor(at),
            None => self.model.text().len(),
        }
    }

    /// One painted line up or down from the cursor, keeping its place across the line. On
    /// the first or last line the cursor goes to the start or the end.
    fn vertical(&self, down: bool) -> usize {
        let head = self.model.head();
        let edge = if down { self.model.text().len() } else { 0 };
        let Some(layout) = self.layout.as_ref() else {
            return edge;
        };
        let Some(at) = layout.position_for_index(head) else {
            return edge;
        };
        let bounds = layout.bounds();
        let step = px(if down { LINE_HEIGHT } else { -LINE_HEIGHT });
        let target = point(at.x, at.y + step + px(LINE_HEIGHT / 2.));
        if target.y < bounds.top() || target.y > bounds.bottom() {
            return edge;
        }
        match layout.index_for_position(target) {
            Ok(at) | Err(at) => self.model.floor(at),
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let m = k.modifiers;
        let command = m.platform || m.control;
        // ⌥ moves by word on a Mac, Ctrl everywhere else; ⌘ goes to the line's ends.
        let by_word = if cfg!(target_os = "macos") {
            m.alt
        } else {
            m.control
        };
        let by_line = cfg!(target_os = "macos") && m.platform;
        let head = self.model.head();
        let selection = self.model.selection();
        let before = self.model.text().len();
        let mut changed = false;
        match k.key.as_str() {
            "enter" if m.shift && self.single_line => {
                cx.emit(InputEvent::SubmitBack);
                cx.stop_propagation();
                return;
            }
            "enter" if m.shift => self.model.replace(None, "\n"),
            "enter" => {
                cx.emit(InputEvent::Submit);
                cx.stop_propagation();
                return;
            }
            "escape" => {
                cx.emit(InputEvent::Cancel);
                cx.stop_propagation();
                return;
            }
            "backspace" => {
                let to = if by_line {
                    self.model.line_at(head).start
                } else if by_word {
                    self.model.word_before(head)
                } else {
                    self.model.previous(head)
                };
                changed = self.model.delete_to(to);
            }
            "delete" => {
                let to = if by_word {
                    self.model.word_after(head)
                } else {
                    self.model.next(head)
                };
                changed = self.model.delete_to(to);
            }
            "left" => {
                let to = if by_line {
                    self.model.line_at(head).start
                } else if by_word {
                    self.model.word_before(head)
                } else if !m.shift && !selection.is_empty() {
                    selection.start
                } else {
                    self.model.previous(head)
                };
                self.model.move_to(to, m.shift);
            }
            "right" => {
                let to = if by_line {
                    self.model.line_at(head).end
                } else if by_word {
                    self.model.word_after(head)
                } else if !m.shift && !selection.is_empty() {
                    selection.end
                } else {
                    self.model.next(head)
                };
                self.model.move_to(to, m.shift);
            }
            "up" => self.model.move_to(self.vertical(false), m.shift),
            "down" => self.model.move_to(self.vertical(true), m.shift),
            "home" => self.model.move_to(self.model.line_at(head).start, m.shift),
            "end" => self.model.move_to(self.model.line_at(head).end, m.shift),
            "v" if command => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.insert(&text, cx);
                }
            }
            // With nothing selected, the whole question is what there is to copy.
            "c" | "x" if command => {
                let text = match self.model.selected_text() {
                    "" => self.model.text(),
                    selected => selected,
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                if k.key == "x" {
                    changed = self.model.delete_to(head);
                }
            }
            "a" if command => self.model.select_all(),
            // Anything else is text (which the platform hands to the input handler below)
            // or a shortcut for the window (⌘W, ⌥A, …).
            _ => return,
        }
        if changed || before != self.model.text().len() {
            cx.emit(InputEvent::Changed);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Focus is not taken by tracking it: a click has to ask for it.
        window.focus(&self.focus);
        let at = self.offset_at(event.position);
        match event.click_count {
            2 => self.model.select(self.model.word_at(at)),
            3.. => self.model.select(self.model.line_at(at)),
            _ => self.model.move_to(at, event.modifiers.shift),
        }
        self.dragging = event.click_count == 1;
        cx.stop_propagation();
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.dragging = false;
            return;
        }
        let at = self.offset_at(event.position);
        if at != self.model.head() {
            self.model.move_to(at, true);
            cx.notify();
        }
    }
}

/// What the platform's text input (typing, dead keys, input methods) asks of the field.
impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.model.bytes_of_utf16_range(&range);
        *adjusted = Some(self.model.range_to_utf16(&range));
        Some(self.model.text()[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.model.selection();
        Some(UTF16Selection {
            range: self.model.range_to_utf16(&selection),
            reversed: self.model.head() == selection.start && !selection.is_empty(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.model
            .marked()
            .map(|range| self.model.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.model.unmark();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|range| self.model.bytes_of_utf16_range(&range));
        let text = self.clean(text);
        self.model.replace(range, &text);
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range.map(|range| self.model.bytes_of_utf16_range(&range));
        let text = self.clean(new_text);
        // The selection inside the new text comes in UTF-16 units of that text.
        let selected = new_selected.map(|selected| {
            let at = |units: usize| {
                let mut seen = 0;
                text.char_indices()
                    .find(|(_, ch)| {
                        let here = seen >= units;
                        seen += ch.len_utf16();
                        here
                    })
                    .map_or(text.len(), |(at, _)| at)
            };
            at(selected.start)..at(selected.end)
        });
        self.model.replace_and_mark(range, &text, selected);
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        element: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.model.bytes_of_utf16_range(&range);
        let Some(layout) = self
            .layout
            .as_ref()
            .filter(|_| !self.model.text().is_empty())
        else {
            return Some(Bounds::new(element.origin, size(px(0.), px(LINE_HEIGHT))));
        };
        let start = layout.position_for_index(range.start)?;
        let end = layout.position_for_index(range.end).unwrap_or(start);
        let width = if end.y == start.y {
            end.x - start.x
        } else {
            px(0.)
        };
        Some(Bounds::new(start, size(width, px(LINE_HEIGHT))))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.model.to_utf16(self.offset_at(point)))
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let focused = self.focus.is_focused(window);
        let text = self.model.text();
        let empty = text.is_empty();
        let font = gpui::font(t.ui_font.clone());
        let run = |len: usize, color, background, underline| TextRun {
            len,
            font: font.clone(),
            color,
            background_color: background,
            underline,
            strikethrough: None,
        };
        let styled = if empty {
            let shown = self.placeholder.clone();
            let runs = vec![run(shown.len(), t.placeholder, None, None)];
            StyledText::new(shown).with_runs(runs)
        } else {
            // Cut where the selection or the text being composed starts and ends.
            let selection = self.model.selection();
            let marked = self.model.marked().unwrap_or(0..0);
            let mut cuts = vec![
                0,
                text.len(),
                selection.start,
                selection.end,
                marked.start,
                marked.end,
            ];
            cuts.sort_unstable();
            cuts.dedup();
            let runs = cuts
                .windows(2)
                .map(|pair| {
                    let (start, end) = (pair[0], pair[1]);
                    let selected = focused && selection.start <= start && end <= selection.end;
                    let composing = marked.start <= start && end <= marked.end;
                    run(
                        end - start,
                        t.text,
                        selected.then(|| t.players[0].opacity(0.3)),
                        composing.then(|| UnderlineStyle {
                            thickness: px(1.),
                            color: Some(t.text),
                            wavy: false,
                        }),
                    )
                })
                .collect();
            StyledText::new(SharedString::from(text.to_string())).with_runs(runs)
        };
        let layout = styled.layout().clone();
        let caret = (focused && self.model.selection().is_empty()).then(|| {
            if empty {
                0
            } else {
                self.model.head()
            }
        });
        let (entity, focus) = (cx.entity(), self.focus.clone());
        // Painted after the text: registers the field with the platform's text input, keeps
        // the painted text for hit tests, and draws the cursor.
        let overlay = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                if let Some(at) = caret.and_then(|at| layout.position_for_index(at)) {
                    let top = at.y + px((LINE_HEIGHT - 16.) / 2.);
                    let bar = Bounds::new(point(at.x, top), size(px(1.5), px(16.)));
                    window.paint_quad(fill(bar, t.text));
                }
                entity.update(cx, |this, _| this.layout = Some(layout.clone()));
            },
        )
        .absolute()
        .size_full();
        div()
            .id(("text-input", cx.entity_id()))
            .track_focus(&self.focus)
            .key_context("TextInput")
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .relative()
            .w_full()
            .min_h(px(LINE_HEIGHT))
            .cursor_text()
            .overflow_hidden()
            .font_family(t.ui_font.clone())
            .text_size(px(14.))
            .line_height(px(LINE_HEIGHT))
            .text_color(t.text)
            .when(self.single_line, |d| d.whitespace_nowrap())
            .child(styled)
            .child(overlay)
    }
}
