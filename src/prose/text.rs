use std::ops::Range;

use super::Hit;

macro_rules! rx {
    ($pattern:literal) => {{
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        RE.get_or_init(|| regex::Regex::new($pattern).expect($pattern))
    }};
}
pub(super) use rx;

pub(super) fn hit(out: &mut Vec<Hit>, rule: &str, line: usize, excerpt: &str) {
    out.push(Hit {
        rule: rule.into(),
        line,
        excerpt: excerpt.trim().into(),
    });
}

pub(super) fn sorted(mut hits: Vec<Hit>) -> Vec<Hit> {
    hits.sort_by(|a, b| (a.line, &a.rule).cmp(&(b.line, &b.rule)));
    hits.dedup_by(|a, b| a.line == b.line && a.rule == b.rule);
    hits
}

pub(super) struct Fence<'a> {
    pub line: usize,
    pub info: &'a str,
    pub body: Vec<&'a str>,
}

pub(super) struct Markdown<'a> {
    pub lines: Vec<&'a str>,
    pub prose: Vec<(usize, &'a str)>,
    pub fences: Vec<Fence<'a>>,
    pub modes: Vec<(usize, &'a str)>,
}

impl<'a> Markdown<'a> {
    pub fn new(input: &'a str) -> Self {
        let input = input.strip_prefix('\u{feff}').unwrap_or(input);
        let lines: Vec<_> = input.lines().collect();
        let mut prose = Vec::new();
        let mut fences = Vec::new();
        let mut modes = Vec::new();
        let frontmatter = (lines.first().is_some_and(|line| line.trim() == "---"))
            .then(|| {
                lines
                    .iter()
                    .skip(1)
                    .position(|line| matches!(line.trim(), "---" | "..."))
            })
            .flatten()
            .map(|i| i + 2)
            .unwrap_or(0);
        let mut open: Option<(char, usize, Fence<'a>)> = None;
        let mut preamble = true;
        let mut comment = false;
        for (i, &raw) in lines.iter().enumerate() {
            let line = i + 1;
            let trimmed = raw.trim();
            if let Some((ch, count, fence)) = open.as_mut() {
                let n = fence_width(raw, *ch);
                if n >= *count && trimmed[n..].trim().is_empty() {
                    fences.push(open.take().unwrap().2);
                } else {
                    fence.body.push(raw);
                }
                continue;
            }
            let mode_line = trimmed
                .strip_prefix("<!--")
                .and_then(|s| s.strip_suffix("-->"))
                .unwrap_or(trimmed)
                .trim();
            if line <= frontmatter || preamble {
                if let Some(value) = mode_line.strip_prefix("mode:") {
                    modes.push((line, value.trim().trim_matches(['\'', '"'])));
                    continue;
                }
            }
            if line <= frontmatter {
                continue;
            }
            if comment || trimmed.starts_with("<!--") {
                comment = !trimmed.contains("-->");
                continue;
            }
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                preamble = false;
            }
            if let Some(ch @ ('`' | '~')) = trimmed.chars().next() {
                let count = fence_width(raw, ch);
                if count >= 3 {
                    let info = trimmed[count..].split_whitespace().next().unwrap_or("");
                    open = Some((
                        ch,
                        count,
                        Fence {
                            line,
                            info,
                            body: Vec::new(),
                        },
                    ));
                    continue;
                }
            }
            prose.push((line, raw));
        }
        if let Some((_, _, fence)) = open {
            fences.push(fence);
        }
        Self {
            lines,
            prose,
            fences,
            modes,
        }
    }

    pub fn paragraphs(&self) -> Vec<&[(usize, &'a str)]> {
        let mut result = Vec::new();
        let mut start = 0;
        for (i, &(line, raw)) in self.prose.iter().enumerate() {
            if i > start && (line != self.prose[i - 1].0 + 1 || block_line(raw)) {
                result.push(&self.prose[start..i]);
                start = i;
            }
            if block_line(raw) {
                if !raw.trim().is_empty() {
                    result.push(&self.prose[i..=i]);
                }
                start = i + 1;
            }
        }
        if start < self.prose.len() {
            result.push(&self.prose[start..]);
        }
        result
    }
}

fn fence_width(raw: &str, ch: char) -> usize {
    let stripped = raw.trim_start_matches(' ');
    if raw.len() - stripped.len() > 3 {
        return 0;
    }
    stripped.chars().take_while(|&c| c == ch).count()
}

pub(super) fn numbered(text: &str) -> bool {
    rx!(r"^\s*\d+[.)]\s+\S").is_match(text)
}

fn block_line(raw: &str) -> bool {
    let text = raw.trim();
    text.is_empty()
        || text.starts_with(['#', '|'])
        || numbered(text)
        || ["- ", "* ", "+ ", "> "]
            .iter()
            .any(|marker| text.starts_with(marker))
}

pub(super) fn inline_code(text: &str) -> Vec<(Range<usize>, &str)> {
    let runs: Vec<_> = rx!(r"`+").find_iter(text).collect();
    let mut result = Vec::new();
    let mut i = 0;
    while let Some(start) = runs.get(i) {
        if let Some((j, end)) = runs
            .iter()
            .enumerate()
            .skip(i + 1)
            .find(|(_, end)| start.len() == end.len())
        {
            result.push((
                start.start()..end.end(),
                text[start.end()..end.start()].trim(),
            ));
            i = j + 1;
        } else {
            i += 1;
        }
    }
    result
}

pub(super) fn links() -> &'static regex::Regex {
    rx!(r#"!?\[([^\]\n]*)\]\(\s*<?([^\s<>()]+)>?(?:\s+"[^"]*")?\s*\)"#)
}

pub(super) fn urls() -> &'static regex::Regex {
    rx!(r#"(?i)\b(?:https?://|www\.)[^\s<>()\[\]`"'“”]+"#)
}

pub(super) fn path_pattern() -> &'static regex::Regex {
    rx!(
        r"(?:[A-Za-z]:)?(?:[./~\\]*[\w@.-]+)?(?:[/\\][\w@.-]+)+|\b[\w@-]+(?:\.[\w@-]+)*\.(?:rs|md|toml|json|jsonl|ts|tsx|js|mjs|py|txt|log|png|jpe?g|webp|gif|svg|yaml|yml|csv|tsv|lock|html|sh|exe)\b"
    )
}

pub(super) fn unit_pattern() -> &'static regex::Regex {
    rx!(r"(?i)\b(?:u(?:nit)?[-_]?\d+(?:[-_][a-z][\w-]*)?|[a-z][a-z0-9_-]*-u\d+)\b")
}

pub(super) fn trim_destination(s: &str) -> &str {
    s.trim_end_matches([
        '.', ',', ';', ':', '!', '?', '。', '，', '；', '：', '！', '？',
    ])
}

pub(super) fn mask(text: &str, spans: impl IntoIterator<Item = Range<usize>>) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for span in spans {
        bytes[span].fill(b' ');
    }
    String::from_utf8(bytes).expect("complete UTF-8 spans")
}

pub(super) fn visible(text: &str) -> String {
    mask(
        text,
        inline_code(text)
            .into_iter()
            .map(|(range, _)| range)
            .chain(
                rx!(r#"(?i)</?picture[ \t]*>|<(?:source|img)[ \t]+(?:[^>"'\r\n]|"[^"\r\n]*"|'[^'\r\n]*')*>"#)
                    .find_iter(text)
                    .map(|tag| tag.range()),
            )
            .chain(
                links()
                    .captures_iter(text)
                    .filter_map(|m| m.get(2).map(|m| m.range())),
            )
            .chain(
                urls()
                    .find_iter(text)
                    .map(|m| m.start()..m.start() + trim_destination(m.as_str()).len()),
            ),
    )
}

pub(super) fn sentence_ranges(visible: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    let list_marker = rx!(r"^\s*\d+[.)]\s+").find(visible).map_or(0, |m| m.end());
    let mut chars = visible.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        let next = chars.peek().map(|(_, ch)| *ch);
        if i < list_marker {
            continue;
        }
        if matches!(ch, '。' | '！' | '？')
            || (matches!(ch, '.' | '!' | '?') && next.is_none_or(|c| c.is_whitespace()))
        {
            let end = i + ch.len_utf8();
            if visible[start..end].chars().any(char::is_alphanumeric) {
                out.push(start..end);
            }
            start = end;
        }
    }
    if visible[start..].chars().any(char::is_alphanumeric)
        || (out.is_empty() && !visible.is_empty())
    {
        out.push(start..visible.len());
    }
    out
}

pub(super) fn normalized(text: &str) -> String {
    text.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | '"' | '*' | '#')
    })
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
    .to_lowercase()
}
