use super::{git::error, Violation, ViolationKind};
use crate::base::Res;
use proc_macro2::{TokenStream, TokenTree};
use regex::Regex;
use std::{collections::BTreeMap, ops::Range, sync::LazyLock};

mod ignore_deferral;

const FIXTURES: &str = "tests/fixtures/slop/**";
const EXAMPLE: &str = "tests/fixtures/slop/examples.rs";

pub(super) struct Rule {
    id: &'static str,
    why: &'static str,
    how: &'static str,
    exemptions: &'static [&'static str],
    example: &'static str,
}

impl Rule {
    pub fn exempts(&self, file: &str) -> bool {
        self.exemptions.iter().any(|glob| {
            glob.strip_suffix("**")
                .map_or(file == *glob, |prefix| file.starts_with(prefix))
        })
    }

    pub fn finding(&self, file: &str, line: usize) -> Violation {
        Violation {
            file: file.into(),
            line,
            rule_id: self.id.into(),
            why: self.why.into(),
            how: self.how.into(),
            example: self.example.into(),
            kind: ViolationKind::Slop,
        }
    }
}

pub(super) const S01: Rule = Rule {
    id: "S01",
    why: "Narration drifts when the code changes.",
    how: "Remove the comment and express the intent in a name, type or test.",
    exemptions: &[FIXTURES],
    example: EXAMPLE,
};
pub(super) const S02: Rule = Rule {
    id: "S02",
    why: "Files over 800 lines make changes harder to review.",
    how: "Split the file along existing responsibilities.",
    exemptions: &[FIXTURES],
    example: EXAMPLE,
};
pub(super) const S03: Rule = Rule {
    id: "S03",
    why: "An upward dependency couples a lower layer to its caller.",
    how: "Pass the dependency through a lower-layer interface or move the caller.",
    exemptions: &[FIXTURES],
    example: EXAMPLE,
};
pub(super) const S04: Rule = Rule {
    id: "S04", why: "Unregistered ignored tests stop exercising their contract.",
    how: "Run the test by default or register the test, reason and owner in engine/arch/ignored.toml.",
    exemptions: &[FIXTURES], example: EXAMPLE,
};
pub(super) const S05: Rule = Rule {
    id: "S05",
    why: "A fixed delay hides a race and is likely to be copied.",
    how: "Wait for the event with a deadline and register the wait in watch's wait-site table.",
    exemptions: &[FIXTURES, "src/base/proc.rs"],
    example: EXAMPLE,
};

pub(super) struct Comment<'a> {
    pub line: usize,
    pub text: &'a str,
    pub header: bool,
}

fn literals(stream: TokenStream, ranges: &mut Vec<Range<usize>>) {
    for tree in stream {
        match tree {
            TokenTree::Literal(literal) => ranges.push(literal.span().byte_range()),
            TokenTree::Group(group) => literals(group.stream(), ranges),
            _ => {}
        }
    }
}

fn skip_block(bytes: &[u8], mut pos: usize) -> usize {
    let mut depth = 0usize;
    while pos < bytes.len() {
        if bytes[pos..].starts_with(b"/*") {
            depth += 1;
            pos += 2;
        } else if bytes[pos..].starts_with(b"*/") {
            depth -= 1;
            pos += 2;
            if depth == 0 {
                break;
            }
        } else {
            pos += 1;
        }
    }
    pos
}

pub(super) fn comments<'a>(file: &str, source: &'a str) -> Res<Vec<Comment<'a>>> {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    let skip = if text.starts_with("#!") && !text.starts_with("#![") {
        text.find('\n').unwrap_or(text.len())
    } else {
        0
    };
    let source = &text[skip..];
    let tokens: TokenStream = source
        .parse()
        .map_err(|e| error("slop_parse", format!("{file}: {e}")))?;
    let mut ranges = Vec::new();
    literals(tokens, &mut ranges);
    ranges.sort_by_key(|range| range.start);
    let mut ranges = ranges.into_iter().peekable();
    let mut found = Vec::new();
    let bytes = source.as_bytes();
    let mut pos = 0;
    let mut line = 1;
    let mut header = true;
    while pos < bytes.len() {
        let old = pos;
        while ranges.peek().is_some_and(|range| range.end <= pos) {
            ranges.next();
        }
        if let Some(range) = ranges.peek().filter(|range| range.contains(&pos)) {
            pos = range.end;
            header = false;
        } else if bytes[pos..].starts_with(b"//") {
            pos = bytes[pos..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(bytes.len(), |length| pos + length);
            let comment = &source[old..pos];
            let doc = comment.starts_with("//!")
                || (comment.starts_with("///") && !comment.starts_with("////"));
            if !doc {
                found.push(Comment {
                    line,
                    text: comment[2..].trim(),
                    header,
                });
            }
        } else if bytes[pos..].starts_with(b"/*") {
            pos = skip_block(bytes, pos);
        } else {
            header &= bytes[pos].is_ascii_whitespace();
            pos += 1;
        }
        line += bytes[old..pos].iter().filter(|&&b| b == b'\n').count();
    }
    Ok(found)
}

pub(super) fn comment_finding(file: &str, comment: Comment<'_>) -> Option<Violation> {
    static ISSUE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"https://[A-Za-z0-9.-]+(?::[0-9]+)?/(?:[^\s<>]+/)?(?:issues?/[0-9]+|(?:rfc/|doc/html/)(?:rfc)?[0-9]+|rfcs/[^\s<>]+|browse/[A-Z]+-[0-9]+)(?:\b|/)",
    ).unwrap()
    });
    static EXTERNAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(?:windows|win32|linux|macos|platform|vendor|dependency|protocol|git|gpui|sqlite|external)\b",
    ).unwrap()
    });
    let text = comment.text;
    if (comment.header
        && (text.starts_with("SPDX-License-Identifier:")
            || text.starts_with("Copyright ")
            || text.starts_with("Licensed under ")))
        || text.starts_with("SAFETY:")
        || ISSUE.is_match(text)
    {
        return None;
    }
    let mut finding = S01.finding(file, comment.line);
    if EXTERNAL.is_match(text) {
        finding.kind = ViolationKind::Comment;
        finding.how = "Submit the external constraint to the comment lane with a why trail or link its issue/RFC.".into();
    }
    Some(finding)
}

#[derive(Default)]
pub(super) struct IgnoreRegistry(Vec<BTreeMap<String, String>>);

impl IgnoreRegistry {
    pub fn parse(text: &str) -> Res<Self> {
        let mut registry = Self::default();
        let mut has_version = false;
        for (index, raw) in text.lines().enumerate() {
            let line = raw.trim();
            let invalid = || {
                error(
                    "slop_ignore_registry",
                    format!(
                        "engine/arch/ignored.toml:{}: invalid ignore registry entry",
                        index + 1
                    ),
                )
            };
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if !has_version {
                if line != "version = 1" {
                    return Err(invalid());
                }
                has_version = true;
                continue;
            }
            if matches!(
                line,
                "[[ignore]]" | "[[ignored]]" | "[[ignores]]" | "[[group_skip]]"
            ) {
                registry.0.push(BTreeMap::new());
                continue;
            }
            let row = registry.0.last_mut().ok_or_else(invalid)?;
            let (key, value) = line.split_once('=').ok_or_else(invalid)?;
            let value = toml_string(value.trim()).ok_or_else(invalid)?;
            if row.insert(key.trim().to_owned(), value).is_some() {
                return Err(invalid());
            }
        }
        if !has_version {
            return Err(error("slop_ignore_registry", "engine/arch/ignored.toml requires version = 1"));
        }
        for row in &registry.0 {
            let resolution = row.get("resolution").map(String::as_str);
            if !row.contains_key("file")
                || !row.contains_key("reason")
                || !(row.contains_key("test") || row.contains_key("group"))
                || row.get("owner").is_none_or(String::is_empty)
                || !matches!(resolution, Some("remove" | "manual_runner" | "deferred_3_1"))
                || (resolution == Some("manual_runner")
                    && row.get("runner").is_none_or(String::is_empty))
            {
                return Err(error(
                    "slop_ignore_registry",
                    "incomplete entry in engine/arch/ignored.toml",
                ));
            }
            if resolution == Some("deferred_3_1") {
                ignore_deferral::readiness_note(row)
                    .map_err(|detail| error("slop_ignore_registry", detail))?;
            }
        }
        Ok(registry)
    }

    pub fn contains(&self, file: &str, test: &str, reason: &str, bare_unique: bool) -> bool {
        let bare = test.rsplit("::").next().unwrap_or(test);
        self.0.iter().any(|row| {
            row.get("file").is_some_and(|value| value == file)
                && row.get("reason").is_some_and(|value| value == reason)
                && row
                    .get("test")
                    .is_some_and(|value| value == test || (bare_unique && value == bare))
        })
    }
}

fn toml_string(value: &str) -> Option<String> {
    if let Some(literal) = value.strip_prefix('\'') {
        let (text, rest) = literal.split_once('\'')?;
        return tail(rest).then(|| text.to_owned());
    }
    let decoder = serde_json::Deserializer::from_str(value);
    let mut stream = decoder.into_iter::<String>();
    let text = stream.next()?.ok()?;
    tail(&value[stream.byte_offset()..]).then_some(text)
}

fn tail(rest: &str) -> bool {
    let rest = rest.trim();
    rest.is_empty() || rest.starts_with('#')
}
