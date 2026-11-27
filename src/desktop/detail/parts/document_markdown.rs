use super::documents::{code_span_link, is_web_link, open_cite, CITE_SCHEME};
use crate::desktop::{components::TextView, theme::Tokened as _};
use gpui_kit::{App, ElementId, SharedString};
use std::path::{Path, PathBuf};

const BRIEF_FIELDS: [&str; 4] = ["GOAL", "SCOPE", "VERIFY", "CONTEXT"];

fn brief_field(line: &str) -> Option<(&'static str, &str)> {
    BRIEF_FIELDS.iter().find_map(|name| {
        let rest = line.strip_prefix(name)?;
        (rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some((*name, rest.trim()))
    })
}

/// `text` as a code span, with enough backticks that any inside it stay text.
fn fenced_inline(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let ticks = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') { " " } else { "" };
    format!("{ticks}{pad}{text}{pad}{ticks}")
}

fn fenced(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}\n{text}\n{fence}")
}

/// A brief as Markdown with its fields as headings, or `None` when it has no fields.
pub(super) fn brief_markdown(text: &str) -> Option<String> {
    let mut preamble: Vec<&str> = Vec::new();
    let mut sections: Vec<(&str, bool, Vec<&str>)> = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        match (!in_fence).then(|| brief_field(line)).flatten() {
            Some((name, rest)) => {
                let lines = if rest.is_empty() { Vec::new() } else { vec![rest] };
                sections.push((name, !rest.is_empty(), lines));
            }
            None => match sections.last_mut() {
                Some((_, _, lines)) => lines.push(line),
                None => preamble.push(line),
            },
        }
    }
    if sections.is_empty() {
        return None;
    }
    let mut out = preamble.join("\n");
    for (name, inline, lines) in sections {
        let filled: Vec<&str> = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
        out.push_str(&format!("\n\n#### {name}\n\n"));
        match name {
            "SCOPE" => {
                let items: Vec<String> = filled.iter().map(|l| format!("- {l}")).collect();
                out.push_str(&items.join("\n"));
            }
            "VERIFY" => out.push_str(&fenced(&filled.join("\n"))),
            _ if inline => out.push_str(&filled.join("\n")),
            _ => out.push_str(lines.join("\n").trim_matches('\n')),
        }
    }
    Some(out.trim_start().to_owned())
}

/// A review stored as JSON, written out for reading. `None` when it is not one. Each finding's
/// location is a link when it names a file inside `project`.
pub(super) fn review_markdown(text: &str, verdict_label: &str, no_findings: &str, project: Option<&Path>, lookup: &dyn Fn(&str) -> String) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let verdict = value.get("verdict")?.as_str()?;
    let word = |finding: &serde_json::Value, keys: &[&str]| {
        keys.iter().find_map(|key| finding.get(*key)?.as_str().map(str::to_owned))
    };
    let mut out = format!("**{verdict_label}: {verdict}**\n");
    let findings = value.get("findings").and_then(|f| f.as_array());
    let count = findings.map_or(0, |f| f.len());
    for finding in findings.into_iter().flatten() {
        let severity = word(finding, &["severity"]).unwrap_or_else(|| "note".into());
        out.push_str(&format!("\n- **{severity}**"));
        if let Some(place) = word(finding, &["location", "file"]) {
            let span = fenced_inline(&place);
            match project.and_then(|project| code_span_link(&place, project, true)) {
                Some(url) => out.push_str(&format!(" [{span}]({url})")),
                None => out.push_str(&format!(" {span}")),
            }
        }
        if let Some(body) = word(finding, &["evidence", "text", "check"]) {
            out.push_str(&format!(" {}", lookup(&body)));
        }
        if let Some(fix) = word(finding, &["fix"]) {
            out.push_str(&format!(" → {fix}"));
        }
    }
    if count == 0 {
        out.push_str(&format!("\n{no_findings}\n"));
    }
    Some(out)
}

pub(super) fn mend_bold(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut fence: Option<(char, usize)> = None;
    for line in text.split_inclusive('\n') {
        let marker = fence_marker(line);
        match (fence, marker) {
            (Some((ch, len)), Some((c, n, rest))) if c == ch && n >= len && rest.trim().is_empty() => {
                fence = None;
                out.push_str(line);
                continue;
            }
            (Some(_), _) => {
                out.push_str(line);
                continue;
            }
            (None, Some((c, n, rest))) if c != '`' || !rest.contains('`') => {
                fence = Some((c, n));
                out.push_str(line);
                continue;
            }
            _ => {}
        }
        if !line.contains("**") {
            out.push_str(line);
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let (mut open, mut i) = (false, 0);
        while i < chars.len() {
            if chars[i] == '`' {
                let ticks = chars[i..].iter().take_while(|c| **c == '`').count();
                let close = (i + ticks..chars.len()).find(|&j| {
                    chars[j] == '`'
                        && (j == 0 || chars[j - 1] != '`')
                        && chars[j..].iter().take_while(|c| **c == '`').count() == ticks
                });
                let end = close.map_or(i + ticks, |j| j + ticks);
                out.extend(&chars[i..end]);
                i = end;
                continue;
            }
            if chars[i] == '*' && chars.get(i + 1) == Some(&'*') {
                out.push_str("**");
                if open {
                    let punctuated = i > 0 && !chars[i - 1].is_alphanumeric() && !chars[i - 1].is_whitespace() && chars[i - 1] != '*';
                    if punctuated && chars.get(i + 2).is_some_and(|c| c.is_alphanumeric()) {
                        out.push(' ');
                    }
                }
                open = !open;
                i += 2;
                continue;
            }
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// A fence line: its character, how many of them, and the rest of the line. Up to three spaces
/// of indentation are allowed.
fn fence_marker(line: &str) -> Option<(char, usize, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let body = &line[indent..];
    let c = body.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = body.chars().take_while(|x| *x == c).count();
    (n >= 3).then(|| (c, n, &body[n..]))
}

/// Markdown, with web links opened in the browser and file references in the editor.
pub(super) fn markdown_view(id: impl Into<ElementId>, text: SharedString, project: Option<PathBuf>, cx: &App) -> TextView {
    TextView::markdown(id, mend_bold(&text), &cx.tokens())
        .on_link_click(move |url, _, window, cx| {
            if url.starts_with(CITE_SCHEME) {
                open_cite(url, project.as_deref(), window, cx);
            } else if is_web_link(url) && crate::desktop::targets::place::focus(cx) {
                cx.open_url(url);
            }
        })
}
