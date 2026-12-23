//! The `##` sections of an instruction file (CLAUDE.md, AGENTS.md and the
//! like). One section is one "rule" in the Agent setup table.
//!
//! Byte ranges are kept, not copies of the text: a later edit must be able to
//! replace exactly one section and leave every other byte of the file alone.

use std::ops::Range;

pub(crate) const MAX_SECTIONS: usize = 300;

#[derive(Debug)]
pub(crate) struct Section {
    /// The heading text as written, without the `##`.
    pub title: String,
    /// 1-based line of the heading.
    pub line: usize,
    /// From after the heading line to the next `#` or `##` heading.
    pub body: Range<usize>,
}

#[derive(Debug)]
pub(crate) struct Parsed {
    pub sections: Vec<Section>,
    /// Lines with text that belong to no section.
    pub outside: usize,
    /// Why the sections of this file cannot be trusted, if so.
    pub unmanaged: Option<&'static str>,
}

/// Titles match when they differ only in case and spacing.
pub(crate) fn norm_title(title: &str) -> String {
    title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Two bodies are the same rule when they differ only in line endings,
/// spaces at line ends, and blank lines at the start or end.
pub(crate) fn norm_body(body: &str) -> String {
    let lines: Vec<&str> = body.lines().map(str::trim_end).collect();
    let from = lines
        .iter()
        .position(|l| !l.is_empty())
        .unwrap_or(lines.len());
    let to = lines
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(from, |i| i + 1);
    lines[from..to].join("\n")
}

/// `(fence character, length)` when the line opens a fenced code block.
fn opens_fence(body: &str) -> Option<(u8, usize)> {
    let ch = *body.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let run = body.bytes().take_while(|&b| b == ch).count();
    // A backtick fence cannot have a backtick after it: that is inline code.
    (run >= 3 && !(ch == b'`' && body[run..].contains('`'))).then_some((ch, run))
}

fn closes_fence(body: &str, ch: u8, len: usize) -> bool {
    let run = body.bytes().take_while(|&b| b == ch).count();
    run >= len && body[run..].trim().is_empty()
}

/// Heading level of a `#`-style heading line (already without its indent).
fn atx_level(body: &str) -> Option<usize> {
    let n = body.bytes().take_while(|&b| b == b'#').count();
    let next = body.as_bytes().get(n);
    ((1..=6).contains(&n) && matches!(next, None | Some(b' ') | Some(b'\t'))).then_some(n)
}

fn atx_title(body: &str) -> String {
    let text = body.trim_start_matches('#').trim();
    // "## Title ##": the closing marks are not part of the title, but the
    // "#" of "C#" is.
    let open = text.trim_end_matches('#');
    if open.len() < text.len() && (open.is_empty() || open.ends_with([' ', '\t'])) {
        return open.trim().to_string();
    }
    text.to_string()
}

/// A line of only `=` or only `-`: under a line of text it turns that text
/// into a heading.
fn is_underline(body: &str) -> bool {
    let t = body.trim_end();
    !t.is_empty() && (t.bytes().all(|b| b == b'=') || t.bytes().all(|b| b == b'-'))
}

/// Plain paragraph text: what an underline would turn into a heading. List
/// items, quotes, table rows and HTML are not.
fn is_paragraph(body: &str) -> bool {
    let t = body.trim();
    if t.is_empty() || t.starts_with(['>', '|', '<']) {
        return false;
    }
    let item = |rest: &str| rest.is_empty() || rest.starts_with([' ', '\t']);
    if let Some(rest) = t.strip_prefix(['-', '*', '+']) {
        if item(rest) {
            return false;
        }
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
        if let Some(rest) = t[digits..].strip_prefix(['.', ')']) {
            if item(rest) {
                return false;
            }
        }
    }
    true
}

/// Split a line into its text without indent, and the indent width.
fn dedent(line: &str) -> (&str, usize) {
    let body = line.trim_start_matches(' ');
    (body, line.len() - body.len())
}

/// The lines outside fenced code blocks, for things that only count there
/// (such as `@file` imports).
pub(crate) fn plain_lines(text: &str) -> Vec<&str> {
    let mut fence: Option<(u8, usize)> = None;
    let mut out = Vec::new();
    for line in text.lines() {
        let (body, indent) = dedent(line);
        match fence {
            Some((ch, len)) => {
                if indent <= 3 && closes_fence(body, ch, len) {
                    fence = None;
                }
            }
            None => {
                fence = (indent <= 3).then(|| opens_fence(body)).flatten();
                if fence.is_none() {
                    out.push(line);
                }
            }
        }
    }
    out
}

pub(crate) fn parse(text: &str) -> Parsed {
    let mut out = Parsed {
        sections: Vec::new(),
        outside: 0,
        unmanaged: None,
    };
    let mut pos = if text.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let mut line_no = 0;
    let mut in_front = false;
    let mut fence: Option<(u8, usize)> = None;
    // Title, heading line and body start of the section being read.
    let mut open: Option<(String, usize, usize)> = None;
    let mut after_text = false;

    while pos < text.len() {
        let start = pos;
        pos = text[start..]
            .find('\n')
            .map_or(text.len(), |i| start + i + 1);
        line_no += 1;
        let line = text[start..pos].trim_end_matches(['\n', '\r']);

        // A frontmatter block at the very top is not content.
        if line_no == 1 && line.trim_end() == "---" {
            in_front = true;
            continue;
        }
        if in_front {
            in_front = !matches!(line.trim_end(), "---" | "...");
            continue;
        }

        let was_text = std::mem::replace(&mut after_text, false);
        let (body, indent) = dedent(line);
        let mut level = None;
        if let Some((ch, len)) = fence {
            if indent <= 3 && closes_fence(body, ch, len) {
                fence = None;
            }
        } else if indent > 3 {
            // Indented: more of a paragraph, or a code block.
            after_text = was_text && !body.trim().is_empty();
        } else if let Some(f) = opens_fence(body) {
            fence = Some(f);
        } else if let Some(n) = atx_level(body) {
            level = Some(n);
        } else if is_underline(body) {
            if was_text {
                out.unmanaged = Some("it uses underlined headings");
            }
        } else {
            after_text = is_paragraph(body);
        }

        let title = if level == Some(2) {
            atx_title(body)
        } else {
            String::new()
        };
        if matches!(level, Some(1 | 2)) {
            if let Some((title, line, from)) = open.take() {
                out.sections.push(Section {
                    title,
                    line,
                    body: from..start,
                });
            }
        }
        if !title.is_empty() {
            open = Some((title, line_no, pos));
        } else if open.is_none() && !line.trim().is_empty() {
            out.outside += 1;
        }
    }
    if let Some((title, line, from)) = open {
        out.sections.push(Section {
            title,
            line,
            body: from..text.len(),
        });
    }
    if out.sections.len() > MAX_SECTIONS {
        out.unmanaged = Some("it has more than 300 sections");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(text: &str) -> Vec<String> {
        parse(text).sections.into_iter().map(|s| s.title).collect()
    }

    fn body<'a>(text: &'a str, title: &str) -> &'a str {
        let p = parse(text);
        let s = p.sections.iter().find(|s| s.title == title).unwrap();
        &text[s.body.clone()]
    }

    #[test]
    fn sections_end_at_the_next_heading_of_level_one_or_two() {
        let text = "# Title\nintro\n\n## One\na\n### Sub\nb\n## Two\nc\n# Other\nd\n## Three\ne";
        let p = parse(text);
        assert_eq!(titles(text), ["One", "Two", "Three"]);
        assert_eq!(body(text, "One"), "a\n### Sub\nb\n");
        assert_eq!(body(text, "Two"), "c\n");
        assert_eq!(body(text, "Three"), "e");
        // "# Title", "intro", "# Other" and "d" belong to no section.
        assert_eq!(p.outside, 4);
        assert_eq!(p.sections[0].line, 4);
        assert!(p.unmanaged.is_none());
    }

    #[test]
    fn headings_inside_code_blocks_are_text() {
        let text = "## Real\n```md\n## Not a heading\n# nor this\n```\n~~~~\n## still code\n~~~\n~~~~\nend\n    ## indented code\n## Next\n";
        assert_eq!(titles(text), ["Real", "Next"]);
        assert!(body(text, "Real").contains("## still code"));
        // Inline code that starts a line is not a fence.
        assert_eq!(titles("## A\n```x``` text\n## B\n"), ["A", "B"]);
    }

    #[test]
    fn frontmatter_bom_and_windows_line_endings() {
        let text = "\u{feff}---\r\npaths: src\r\n---\r\n## One\r\ntext\r\n## Two\r\n";
        let p = parse(text);
        assert_eq!(titles(text), ["One", "Two"]);
        assert_eq!(body(text, "One"), "text\r\n");
        assert_eq!((p.outside, p.sections[0].line), (0, 4));
        // The "---" lines of the frontmatter are not underlines.
        assert!(p.unmanaged.is_none());
    }

    #[test]
    fn heading_shapes() {
        assert_eq!(
            titles("##No space\n## Closed ##\n##\n## C#\n  ## Indented\n"),
            ["Closed", "C#", "Indented"]
        );
        assert_eq!(titles("## Tab\there\n####### seven\n"), ["Tab\there"]);
        assert_eq!(norm_title("  Code   STYLE "), "code style");
    }

    #[test]
    fn underlined_headings_make_the_file_unmanaged() {
        assert!(parse("Title\n=====\n\n## A\n").unmanaged.is_some());
        assert!(parse("## A\nSub title\n---\ntext\n").unmanaged.is_some());
        // A rule line after a blank line, a list item, a heading or a table
        // row is only a line.
        for ok in [
            "## A\n\n---\n\ntext\n",
            "## A\n- item\n---\n",
            "## A\n---\n",
            "| a | b |\n|---|---|\n",
            "## A\n```\ntext\n---\n```\n",
        ] {
            assert!(parse(ok).unmanaged.is_none(), "{ok:?}");
        }
    }

    #[test]
    fn body_comparison_ignores_spacing_only() {
        assert_eq!(norm_body("\r\n\r\n- a  \r\n- b\r\n\r\n"), "- a\n- b");
        assert_eq!(norm_body("- a\n\n- b"), "- a\n\n- b");
        assert_ne!(norm_body("- a\n- b"), norm_body("- a\n- c"));
        assert_eq!(norm_body("\n \n"), "");
    }

    #[test]
    fn plain_lines_skip_code_blocks() {
        let text = "@a.md\n```\n@b.md\n```\ntext @c.md\n";
        assert_eq!(plain_lines(text), ["@a.md", "text @c.md"]);
    }

    #[test]
    fn empty_and_headingless_files() {
        let p = parse("");
        assert!(p.sections.is_empty() && p.outside == 0);
        let p = parse("just\ntext\n");
        assert_eq!((p.sections.len(), p.outside), (0, 2));
    }
}
