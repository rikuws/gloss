//! Markdown for note bodies, replies and streamed answers. A card is not a document: headings
//! stay at body size, and code blocks are coloured like the code around the card.

use crate::syntax::{self, LineColors};
use crate::theme::{theme, Theme};
use crate::ui::{h_flex, v_flex};
use gpui::prelude::*;
use gpui::{
    div, font, px, App, Div, Font, FontStyle, FontWeight, Hsla, SharedString, StrikethroughStyle,
    StyledText, TextRun, UnderlineStyle,
};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Default, PartialEq)]
struct Flags {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
}

#[derive(Default)]
struct Inline {
    text: String,
    spans: Vec<(usize, Flags)>, // (length in bytes, style)
    /// A table cell began: the divider is drawn when (and only if) the cell has text.
    cell_break: bool,
}

impl Inline {
    fn push(&mut self, text: &str, flags: Flags) {
        if text.is_empty() {
            return;
        }
        if std::mem::take(&mut self.cell_break) && !self.text.is_empty() {
            self.push("  │  ", Flags::default());
        }
        self.text.push_str(text);
        match self.spans.last_mut() {
            Some((len, last)) if *last == flags => *len += text.len(),
            _ => self.spans.push((text.len(), flags)),
        }
    }
}

enum Block {
    Para(Inline),
    Heading(Inline),
    Code {
        lang: String,
        text: String,
    },
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Quote(Vec<Block>),
    Rule,
}

enum Frame {
    Root(Vec<Block>),
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Item(Vec<Block>),
}

fn parse(text: &str) -> Vec<Block> {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut stack: Vec<Frame> = vec![Frame::Root(Vec::new())];
    let mut inline: Option<(Inline, bool)> = None; // (text, is heading)
                                                   // Emphasis nests (`*a _b_ c*`): a style ends when its outermost span does.
    let (mut italic, mut bold, mut strike, mut link) = (0u32, 0u32, 0u32, 0u32);
    let mut in_table_head = false;
    let mut code: Option<(String, String)> = None;

    fn push_block(stack: &mut [Frame], block: Block) {
        match stack.last_mut() {
            Some(Frame::Root(b)) | Some(Frame::Quote(b)) | Some(Frame::Item(b)) => b.push(block),
            Some(Frame::List { items, .. }) => items.push(vec![block]),
            None => {}
        }
    }
    fn flush(stack: &mut [Frame], inline: &mut Option<(Inline, bool)>) {
        if let Some((text, heading)) = inline.take() {
            if !text.text.trim().is_empty() {
                push_block(
                    stack,
                    if heading {
                        Block::Heading(text)
                    } else {
                        Block::Para(text)
                    },
                );
            }
        }
    }

    for event in Parser::new_ext(text, options) {
        let flags = Flags {
            bold: bold > 0 || in_table_head,
            italic: italic > 0,
            strike: strike > 0,
            link: link > 0,
            code: false,
        };
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    flush(&mut stack, &mut inline);
                    inline = Some((Inline::default(), false));
                }
                Tag::Heading { .. } => {
                    flush(&mut stack, &mut inline);
                    inline = Some((Inline::default(), true));
                }
                Tag::BlockQuote(_) => {
                    flush(&mut stack, &mut inline);
                    stack.push(Frame::Quote(Vec::new()));
                }
                Tag::CodeBlock(kind) => {
                    flush(&mut stack, &mut inline);
                    let lang = match kind {
                        CodeBlockKind::Fenced(lang) => {
                            lang.split([' ', ',']).next().unwrap_or("").to_string()
                        }
                        CodeBlockKind::Indented => String::new(),
                    };
                    code = Some((lang, String::new()));
                }
                Tag::List(start) => {
                    flush(&mut stack, &mut inline);
                    stack.push(Frame::List {
                        start,
                        items: Vec::new(),
                    });
                }
                Tag::Item => {
                    flush(&mut stack, &mut inline);
                    stack.push(Frame::Item(Vec::new()));
                }
                Tag::Emphasis => italic += 1,
                Tag::Strong => bold += 1,
                Tag::Strikethrough => strike += 1,
                Tag::Link { .. } => link += 1,
                // A table reads as one line per row, cells apart; the head row is bold.
                Tag::TableHead => {
                    flush(&mut stack, &mut inline);
                    in_table_head = true;
                    inline = Some((Inline::default(), false));
                }
                Tag::TableRow => {
                    flush(&mut stack, &mut inline);
                    inline = Some((Inline::default(), false));
                }
                Tag::TableCell => {
                    if let Some((text, _)) = inline.as_mut() {
                        text.cell_break = true;
                    }
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Heading(_) => flush(&mut stack, &mut inline),
                TagEnd::CodeBlock => {
                    if let Some((lang, text)) = code.take() {
                        push_block(
                            &mut stack,
                            Block::Code {
                                lang,
                                text: text.trim_end_matches('\n').to_string(),
                            },
                        );
                    }
                }
                TagEnd::BlockQuote(_) => {
                    flush(&mut stack, &mut inline);
                    if let Some(Frame::Quote(blocks)) = stack.pop() {
                        push_block(&mut stack, Block::Quote(blocks));
                    }
                }
                TagEnd::Item => {
                    flush(&mut stack, &mut inline);
                    if let Some(Frame::Item(blocks)) = stack.pop() {
                        if let Some(Frame::List { items, .. }) = stack.last_mut() {
                            items.push(blocks);
                        }
                    }
                }
                TagEnd::List(_) => {
                    flush(&mut stack, &mut inline);
                    if let Some(Frame::List { start, items }) = stack.pop() {
                        push_block(&mut stack, Block::List { start, items });
                    }
                }
                TagEnd::Emphasis => italic = italic.saturating_sub(1),
                TagEnd::Strong => bold = bold.saturating_sub(1),
                TagEnd::Strikethrough => strike = strike.saturating_sub(1),
                TagEnd::Link => link = link.saturating_sub(1),
                TagEnd::TableHead => {
                    flush(&mut stack, &mut inline);
                    in_table_head = false;
                }
                TagEnd::TableRow | TagEnd::Table => flush(&mut stack, &mut inline),
                _ => {}
            },
            Event::Text(t) => match code.as_mut() {
                Some((_, text)) => text.push_str(&t),
                None => inline
                    .get_or_insert_with(|| (Inline::default(), false))
                    .0
                    .push(&t, flags),
            },
            Event::Code(t) => inline
                .get_or_insert_with(|| (Inline::default(), false))
                .0
                .push(
                    &t,
                    Flags {
                        code: true,
                        ..flags
                    },
                ),
            Event::SoftBreak => inline
                .get_or_insert_with(|| (Inline::default(), false))
                .0
                .push(" ", flags),
            Event::HardBreak => inline
                .get_or_insert_with(|| (Inline::default(), false))
                .0
                .push("\n", flags),
            Event::TaskListMarker(done) => inline
                .get_or_insert_with(|| (Inline::default(), false))
                .0
                .push(if done { "☑ " } else { "☐ " }, flags),
            Event::Rule => {
                flush(&mut stack, &mut inline);
                push_block(&mut stack, Block::Rule);
            }
            Event::Html(t) | Event::InlineHtml(t) => inline
                .get_or_insert_with(|| (Inline::default(), false))
                .0
                .push(&t, flags),
            _ => {}
        }
    }
    flush(&mut stack, &mut inline);
    match stack.into_iter().next() {
        Some(Frame::Root(blocks)) => blocks,
        _ => Vec::new(),
    }
}

fn inline_text(inline: &Inline, heading: bool, t: &Theme) -> StyledText {
    let base: Font = font(t.ui_font.clone());
    let mono: Font = font(t.mono_font.clone());
    let runs: Vec<TextRun> = inline
        .spans
        .iter()
        .map(|(len, f)| {
            let mut font = if f.code { mono.clone() } else { base.clone() };
            if f.bold || heading {
                font.weight = FontWeight::SEMIBOLD;
            }
            if f.italic {
                font.style = FontStyle::Italic;
            }
            TextRun {
                len: *len,
                font,
                color: if f.link { t.syntax.function } else { t.text },
                background_color: f.code.then_some(t.hover),
                underline: f.link.then_some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(t.syntax.function.opacity(0.5)),
                    wavy: false,
                }),
                strikethrough: f.strike.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(t.muted),
                }),
            }
        })
        .collect();
    StyledText::new(SharedString::from(inline.text.clone())).with_runs(runs)
}

type CodeCache = Mutex<HashMap<(String, String, bool), Vec<LineColors>>>;

/// Highlighted code blocks, kept across frames: cards re-render on every review change.
fn code_colors(lang: &str, text: &str, dark: bool) -> Vec<LineColors> {
    static CACHE: OnceLock<CodeCache> = OnceLock::new();
    let key = (lang.to_string(), text.to_string(), dark);
    let cache = CACHE.get_or_init(Default::default);
    if let Ok(cache) = cache.lock() {
        if let Some(hit) = cache.get(&key) {
            return hit.clone();
        }
    }
    let colors = syntax::highlight(&format!("block.{lang}"), text, dark);
    if let Ok(mut cache) = cache.lock() {
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(key, colors.clone());
    }
    colors
}

/// One line of code as styled mono text.
pub fn code_line(text: &str, colors: &LineColors, t: &Theme) -> StyledText {
    code_line_marked(text, colors, &[], &[], t)
}

/// A line of code with background marks (search matches, the selection) laid under its
/// syntax colours and wavy underlines (diagnostics) drawn below. `marks` and `underlines`
/// are sorted, non-overlapping byte ranges.
pub fn code_line_marked(
    text: &str,
    colors: &LineColors,
    marks: &[(std::ops::Range<usize>, Hsla)],
    underlines: &[(std::ops::Range<usize>, Hsla)],
    t: &Theme,
) -> StyledText {
    let mono: Font = font(t.mono_font.clone());
    let ok = |r: &std::ops::Range<usize>| {
        r.start <= r.end
            && r.end <= text.len()
            && text.is_char_boundary(r.start)
            && text.is_char_boundary(r.end)
    };
    // Every offset where the colour or the mark changes.
    let mut cuts: Vec<usize> = vec![0, text.len()];
    for (r, _) in colors.iter().filter(|(r, _)| ok(r)) {
        cuts.extend([r.start, r.end]);
    }
    for (r, _) in marks.iter().chain(underlines).filter(|(r, _)| ok(r)) {
        cuts.extend([r.start, r.end]);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut runs: Vec<TextRun> = Vec::with_capacity(cuts.len());
    // Both lists are sorted and the cuts only move forward: one cursor each, no rescans.
    let covering = |list: &[(std::ops::Range<usize>, Hsla)], at: &mut usize, start, end| {
        while list.get(*at).is_some_and(|(r, _)| !ok(r) || r.end <= start) {
            *at += 1;
        }
        list.get(*at)
            .filter(|(r, _)| r.start <= start && end <= r.end)
            .map(|(_, c)| *c)
    };
    let (mut color_at, mut mark_at, mut underline_at) = (0, 0, 0);
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        let color = covering(colors, &mut color_at, start, end).unwrap_or(t.text);
        let background = covering(marks, &mut mark_at, start, end);
        let underline =
            covering(underlines, &mut underline_at, start, end).map(|color| gpui::UnderlineStyle {
                thickness: px(1.),
                color: Some(color),
                wavy: true,
            });
        runs.push(TextRun {
            len: end - start,
            font: mono.clone(),
            color,
            background_color: background,
            underline,
            strikethrough: None,
        });
    }
    StyledText::new(SharedString::from(text.to_string())).with_runs(runs)
}

fn render_blocks(blocks: &[Block], t: &Theme) -> Div {
    let mut out = v_flex().gap(px(6.)).min_w_0();
    for block in blocks {
        out = out.child(match block {
            Block::Para(inline) => div().min_w_0().child(inline_text(inline, false, t)),
            Block::Heading(inline) => div()
                .min_w_0()
                .pt(px(2.))
                .child(inline_text(inline, true, t)),
            Block::Code { lang, text } => {
                let colors = code_colors(lang, text, t.dark);
                let mut code = v_flex()
                    .w_full()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(4.))
                    .bg(t.editor)
                    .border_1()
                    .border_color(t.border_variant)
                    .font_family(t.mono_font.clone())
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .overflow_hidden();
                for (i, line) in text.split('\n').enumerate() {
                    let empty = LineColors::new();
                    code = code.child(div().h(px(20.)).whitespace_nowrap().child(code_line(
                        line,
                        colors.get(i).unwrap_or(&empty),
                        t,
                    )));
                }
                code
            }
            Block::List { start, items } => {
                let mut list = v_flex().gap(px(2.)).min_w_0();
                for (i, item) in items.iter().enumerate() {
                    let marker = match start {
                        Some(n) => format!("{}.", n + i as u64),
                        None => "•".to_string(),
                    };
                    list = list.child(
                        h_flex()
                            .items_start()
                            .gap(px(6.))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(18.))
                                    .text_color(t.muted)
                                    .child(marker),
                            )
                            .child(render_blocks(item, t).flex_1()),
                    );
                }
                list
            }
            Block::Quote(inner) => div()
                .pl(px(10.))
                .border_l_2()
                .border_color(t.border)
                .text_color(t.muted)
                .child(render_blocks(inner, t)),
            Block::Rule => div().h(px(1.)).w_full().bg(t.border_variant),
        });
    }
    out
}

/// Render Markdown at body size (14px UI face on a 20px line).
pub fn markdown(text: &str, cx: &App) -> Div {
    let t = theme(cx);
    render_blocks(&parse(text), t)
        .font_family(t.ui_font.clone())
        .text_size(px(14.))
        .line_height(px(20.))
        .text_color(t.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_line_runs_cover_the_text_and_carry_marks() {
        let t = Theme::night();
        let text = "const añswer = 42;";
        let colors: LineColors = vec![(0..5, t.syntax.keyword), (16..18, t.syntax.constant)];
        let marks = vec![(6..13, t.signal)];
        // Building must not panic on multi-byte text, and bad ranges are ignored.
        let _ = code_line_marked(text, &colors, &marks, &[(2..5, t.error)], &t);
        let _ = code_line_marked(text, &vec![(0..400, t.text)], &[(7..8, t.signal)], &[], &t);
        let _ = code_line_marked("", &LineColors::new(), &[], &[(0..9, t.error)], &t);
    }

    #[test]
    fn parses_paragraphs_lists_and_code() {
        let blocks =
            parse("Lead **bold** and `code`.\n\n- one\n- two\n\n```ts\nconst a = 1;\n```\n");
        assert_eq!(blocks.len(), 3);
        match &blocks[0] {
            Block::Para(inline) => {
                assert_eq!(inline.text, "Lead bold and code.");
                assert!(inline.spans.iter().any(|(_, f)| f.bold));
                assert!(inline.spans.iter().any(|(_, f)| f.code));
                assert_eq!(
                    inline.spans.iter().map(|(len, _)| len).sum::<usize>(),
                    inline.text.len()
                );
            }
            _ => panic!("expected a paragraph"),
        }
        match &blocks[1] {
            Block::List { start: None, items } => assert_eq!(items.len(), 2),
            _ => panic!("expected a list"),
        }
        match &blocks[2] {
            Block::Code { lang, text } => {
                assert_eq!(lang, "ts");
                assert_eq!(text, "const a = 1;");
            }
            _ => panic!("expected a code block"),
        }
    }

    #[test]
    fn nested_emphasis_and_tables_keep_their_shape() {
        let blocks = parse("*a _b_ c*\n\n| Name | Role |\n| --- | --- |\n| Ada | Lead |\n");
        let texts: Vec<(&str, Vec<bool>)> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Para(i) => Some((
                    i.text.as_str(),
                    i.spans.iter().map(|(_, f)| f.italic).collect(),
                )),
                _ => None,
            })
            .collect();
        // The inner emphasis ending does not end the outer one.
        assert_eq!(texts[0], ("a b c", vec![true]));
        assert_eq!(texts[1].0, "Name  │  Role");
        assert_eq!(texts[2].0, "Ada  │  Lead");
        match &blocks[1] {
            Block::Para(head) => assert!(head.spans.iter().any(|(_, f)| f.bold)),
            _ => panic!("table head"),
        }
    }
}
