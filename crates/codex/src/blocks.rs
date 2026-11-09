//! A page's Markdown body as typed blocks for the window, so it renders text and never parses Markdown
//! or inserts HTML. Raw HTML in a page is dropped, never passed on.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// One block of a page's body. The composition root maps it to the window's own type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        text: String,
    },
    ListItem {
        text: String,
    },
    Quote {
        text: String,
    },
    Code {
        text: String,
    },
    /// A diagram in a page, by its language (`mermaid`, `dot`): the window cannot draw it, so it shows its
    /// source, saying so (S062).
    Diagram {
        kind: String,
        source: String,
    },
}

/// The fenced languages read as diagrams.
const DIAGRAMS: &[&str] = &["mermaid", "dot", "graphviz", "plantuml", "d2"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Heading(u8),
    Paragraph,
    Item,
    Code,
}

/// Parses a page's Markdown into blocks, in order. Links keep their text, images their alt text,
/// inline code its text; a table's rows become paragraphs, cells joined by " | ".
pub fn blocks(body_md: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut quote_depth = 0usize;
    let mut items = 0usize;
    let mut open: Option<Open> = None;
    let mut text = String::new();
    let mut diagram: Option<String> = None;
    let flush = |out: &mut Vec<Block>, open: Option<Open>, text: &mut String, quoted: bool| {
        let t = std::mem::take(text);
        let t = if matches!(open, Some(Open::Code)) {
            t.trim_end_matches('\n').to_string()
        } else {
            t.trim().to_string()
        };
        if t.is_empty() {
            return;
        }
        out.push(match open {
            Some(Open::Heading(level)) => Block::Heading { level, text: t },
            Some(Open::Code) => Block::Code { text: t },
            Some(Open::Item) => Block::ListItem { text: t },
            _ if quoted => Block::Quote { text: t },
            _ => Block::Paragraph { text: t },
        });
    };
    for event in Parser::new_ext(
        body_md,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    ) {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut out, open, &mut text, quote_depth > 0);
                open = Some(Open::Heading(level_number(level)));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(&mut out, open, &mut text, quote_depth > 0);
                open = Some(Open::Code);
                if let pulldown_cmark::CodeBlockKind::Fenced(info) = kind {
                    let lang = info.split_whitespace().next().unwrap_or("").to_lowercase();
                    diagram = DIAGRAMS.contains(&lang.as_str()).then_some(lang);
                }
            }
            Event::End(TagEnd::CodeBlock) if diagram.is_some() => {
                let source = std::mem::take(&mut text).trim_end_matches('\n').to_string();
                if let Some(kind) = diagram.take() {
                    out.push(Block::Diagram { kind, source });
                }
                open = (items > 0).then_some(Open::Item);
            }
            Event::Start(Tag::Item) => {
                flush(&mut out, open, &mut text, quote_depth > 0);
                items += 1;
                open = Some(Open::Item);
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&mut out, open, &mut text, quote_depth > 0);
                quote_depth += 1;
            }
            Event::Start(Tag::Paragraph | Tag::TableRow | Tag::TableHead) => {
                if items == 0 {
                    flush(&mut out, open, &mut text, quote_depth > 0);
                    open = Some(Open::Paragraph);
                } else if !text.trim().is_empty() {
                    text.push(' ');
                }
            }
            Event::Start(Tag::TableCell) if !text.is_empty() => text.push_str(" | "),
            Event::End(TagEnd::Heading(_) | TagEnd::CodeBlock) => {
                flush(&mut out, open, &mut text, quote_depth > 0);
                open = (items > 0).then_some(Open::Item);
            }
            Event::End(TagEnd::Paragraph | TagEnd::TableRow | TagEnd::TableHead) if items == 0 => {
                flush(&mut out, open, &mut text, quote_depth > 0);
                open = None;
            }
            Event::End(TagEnd::Item) => {
                flush(&mut out, open, &mut text, quote_depth > 0);
                items = items.saturating_sub(1);
                open = (items > 0).then_some(Open::Item);
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut out, open, &mut text, quote_depth > 0);
                quote_depth = quote_depth.saturating_sub(1);
                open = None;
            }
            Event::Text(t) | Event::Code(t) => text.push_str(&t),
            Event::SoftBreak => text.push(' '),
            Event::HardBreak => text.push('\n'),
            _ => {}
        }
    }
    flush(&mut out, open, &mut text, quote_depth > 0);
    out
}

fn level_number(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}
