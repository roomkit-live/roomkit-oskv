//! Render CommonMark as inert text and style ranges. Never open links, load
//! images, interpret HTML, or pass this display text to the input driver.
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct StyledText {
    pub text: String,
    pub spans: Vec<(Range<usize>, Style)>,
}

impl StyledText {
    fn push(&mut self, s: &str, style: Style) {
        if s.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(s);
        if style != Style::default() {
            self.spans.push((start..self.text.len(), style));
        }
    }

    #[cfg(target_os = "macos")]
    pub fn prefix(&self, end: usize) -> Self {
        let spans = self
            .spans
            .iter()
            .take_while(|(r, _)| r.start < end)
            .map(|(r, s)| (r.start..r.end.min(end), *s))
            .collect();
        Self {
            text: self.text[..end].to_owned(),
            spans,
        }
    }
}

pub fn parse(source: &str, complete: bool) -> StyledText {
    let mut out = StyledText::default();
    let mut style = Style::default();
    let mut parents = Vec::new();
    let mut lists = Vec::new();
    let mut line_break = false;
    let mut first_cell = true;
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        if line_break && !matches!(event, Event::End(_)) {
            if !out.text.is_empty() && !out.text.ends_with('\n') {
                out.text.push('\n');
            }
            line_break = false;
        }
        match event {
            Event::Start(tag) => {
                parents.push(style);
                match tag {
                    Tag::Strong | Tag::Heading { .. } | Tag::TableHead => style.bold = true,
                    Tag::Emphasis | Tag::BlockQuote(_) => style.italic = true,
                    Tag::Strikethrough => style.strike = true,
                    Tag::CodeBlock(_) => style.code = true,
                    Tag::List(number) => {
                        lists.push(number);
                        line_break = true;
                    }
                    Tag::Item => {
                        if let Some(Some(i)) = lists.last_mut() {
                            out.push(&format!("{i}. "), style);
                            *i += 1;
                        } else {
                            out.push("• ", style);
                        }
                    }
                    Tag::TableCell => {
                        if !first_cell {
                            out.push("  ·  ", style);
                        }
                        first_cell = false;
                    }
                    _ => {}
                }
            }
            Event::End(tag) => {
                style = parents.pop().unwrap_or_default();
                match tag {
                    TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::CodeBlock => {
                        line_break = true
                    }
                    TagEnd::List(_) => {
                        lists.pop();
                        line_break = true;
                    }
                    TagEnd::TableHead | TagEnd::TableRow => {
                        first_cell = true;
                        line_break = true;
                    }
                    _ => {}
                }
            }
            Event::Text(text) => {
                // The parser reports unmatched delimiters as literal text.
                // Do not flash half a delimiter or a link destination on screen.
                if !complete && !style.code {
                    let raw = &source[range.clone()];
                    if range.end == source.len() {
                        out.push(text.trim_end_matches(['*', '_', '~', '`', '[']), style);
                        continue;
                    }
                    if matches!(raw, "[" | "![") {
                        break;
                    }
                    if matches!(raw, "*" | "**" | "***" | "`" | "~~" | "_") {
                        continue;
                    }
                }
                out.push(&text, style);
            }
            Event::Code(text) => out.push(
                &text,
                Style {
                    code: true,
                    ..style
                },
            ),
            Event::SoftBreak => out.push(" ", style),
            Event::HardBreak | Event::Rule => line_break = true,
            Event::TaskListMarker(checked) => out.push(if checked { "☑ " } else { "☐ " }, style),
            _ => {}
        }
    }
    let end = out.text.trim_end().len();
    out.text.truncate(end);
    out.spans.retain_mut(|(r, _)| {
        r.end = r.end.min(end);
        r.start < r.end
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inert_rich_text() {
        let m = parse(
            "🤖 **Result** *correct* `a_b` ~~test~~ [site](https://example.org) ![photo](bad) <b>here</b>",
            true,
        );
        assert_eq!(m.text, "🤖 Result correct a_b test site photo here");
        assert_eq!(m.spans.len(), 4);
        assert_eq!(&m.text[m.spans[0].0.clone()], "Result");
        assert!(
            m.spans[0].1.bold && m.spans[1].1.italic && m.spans[2].1.code && m.spans[3].1.strike
        );
    }
    #[test]
    fn blocks_and_literals() {
        let m = parse(
            "## Math\n\n1. **52**\n2. 2 * 14\n\n- file_en_2.pdf\n- **`test`**",
            true,
        );
        assert_eq!(m.text, "Math\n1. 52\n2. 2 * 14\n• file_en_2.pdf\n• test");
        let (_, s) = m.spans.last().unwrap();
        assert!(s.bold && s.code);
        assert_eq!(
            parse("| A | B |\n|---|---|\n| 1 | 2 |", true).text,
            "A  ·  B\n1  ·  2"
        );
    }
}
