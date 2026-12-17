//! Markdown for note bodies, replies and streamed answers. A card is not a document: headings
//! stay at body size, and code blocks are coloured like the code around the card.

use crate::syntax::{self, LineColors};
use crate::theme::{theme, Theme, MONO_FONT, UI_FONT};
use crate::ui::{h_flex, v_flex};
use gpui::prelude::*;
use gpui::{
    div, font, px, App, Div, Font, FontStyle, FontWeight, SharedString, StrikethroughStyle,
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
}

impl Inline {
    fn push(&mut self, text: &str, flags: Flags) {
        if text.is_empty() {
            return;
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
    let mut flags = Flags::default();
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
                Tag::Emphasis => flags.italic = true,
                Tag::Strong => flags.bold = true,
                Tag::Strikethrough => flags.strike = true,
                Tag::Link { .. } => flags.link = true,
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
                TagEnd::Emphasis => flags.italic = false,
                TagEnd::Strong => flags.bold = false,
                TagEnd::Strikethrough => flags.strike = false,
                TagEnd::Link => flags.link = false,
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
    let base: Font = font(UI_FONT);
    let mono: Font = font(MONO_FONT);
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
    let mono: Font = font(MONO_FONT);
    let mut runs: Vec<TextRun> = Vec::new();
    let mut at = 0usize;
    let mut run = |len: usize, color| {
        if len > 0 {
            runs.push(TextRun {
                len,
                font: mono.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
    };
    for (range, color) in colors {
        if range.start < at
            || range.end > text.len()
            || !text.is_char_boundary(range.start)
            || !text.is_char_boundary(range.end)
        {
            continue;
        }
        run(range.start - at, t.text);
        run(range.end - range.start, *color);
        at = range.end;
    }
    run(text.len() - at, t.text);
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
                    .font_family(MONO_FONT)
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
        .font_family(UI_FONT)
        .text_size(px(14.))
        .line_height(px(20.))
        .text_color(t.text)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
