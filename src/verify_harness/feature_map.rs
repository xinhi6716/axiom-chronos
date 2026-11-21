use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub enum MapProfile {
    Verify,
    Repro,
}

#[derive(Debug, PartialEq, Eq)]
pub struct MapIssue {
    pub file: String,
    pub rule: String,
}

pub fn lint(dir: &Path, profile: MapProfile) -> Vec<MapIssue> {
    let mut issues = Vec::new();
    match profile {
        MapProfile::Verify => verify(dir, &mut issues),
        MapProfile::Repro => repro(dir, &mut issues),
    }
    issues
}

const INDEX: [&str; 5] = [
    "Baseline preconditions",
    "Driving conventions",
    "Proof and skip reporting",
    "Feature entry contract",
    "Features",
];
const REPRO: [&str; 7] = [
    "How a user gets there",
    "How the control adapter drives it",
    "Stable selectors",
    "States to exercise",
    "Preconditions and setup",
    "Evidence and cross-check",
    "Gotchas",
];

fn flag(issues: &mut Vec<MapIssue>, file: &str, rule: impl Into<String>) {
    issues.push(MapIssue {
        file: file.into(),
        rule: rule.into(),
    });
}

fn read(path: &Path, file: &str, issues: &mut Vec<MapIssue>) -> Option<String> {
    let result = fs::symlink_metadata(path).and_then(|metadata| {
        if !metadata.is_file() {
            return Err(std::io::Error::other("expected a regular Markdown file"));
        }
        fs::read_to_string(path)
    });
    match result {
        Ok(text) => Some(text),
        Err(error) => {
            flag(issues, file, format!("cannot read Markdown: {error}"));
            None
        }
    }
}

fn markdown_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut fence: Option<(u8, usize)> = None;
    text.lines().enumerate().filter_map(move |(line_no, line)| {
        let trimmed = line.trim_start_matches(' ');
        if line.len() - trimmed.len() > 3 {
            return None;
        }
        if let Some(marker @ (b'\x60' | b'~')) = trimmed.bytes().next() {
            let count = trimmed.bytes().take_while(|&b| b == marker).count();
            if let Some((open, min)) = fence {
                if marker == open && count >= min && trimmed[count..].trim().is_empty() {
                    fence = None;
                }
                return None;
            }
            if count >= 3 {
                fence = Some((marker, count));
                return None;
            }
        }
        fence.is_none().then_some((line_no, trimmed))
    })
}

pub(super) fn headings(text: &str) -> impl Iterator<Item = (usize, usize, &str)> {
    markdown_lines(text).filter_map(|(line_no, trimmed)| {
        let level = trimmed.bytes().take_while(|&b| b == b'#').count();
        if !(1..=6).contains(&level) || !trimmed[level..].starts_with([' ', '\t']) {
            return None;
        }
        let heading = trimmed[level..].trim();
        let title = heading.trim_end_matches('#').trim_end();
        Some((line_no, level, title))
    })
}

fn after_code_span(text: &str) -> &str {
    let width = text.bytes().take_while(|&byte| byte == 0x60).count();
    let literal = &text[width..];
    let mut rest = literal;
    while let Some(start) = rest.find('`') {
        let run = &rest[start..];
        let len = run.bytes().take_while(|&byte| byte == 0x60).count();
        rest = &run[len..];
        if len == width {
            return rest;
        }
    }
    literal
}

fn link_target(label: &str) -> Option<(&str, &str)> {
    let mut text = label;
    let mut depth = 1;
    loop {
        text = &text[text.find(['`', '[', ']', '\\'])?..];
        match text.as_bytes()[0] {
            0x60 => text = after_code_span(text),
            b'\\' if text.as_bytes().get(1).is_some_and(u8::is_ascii_punctuation) => {
                text = &text[2..];
            }
            b'[' => {
                depth += 1;
                text = &text[1..];
            }
            b']' if depth == 1 => {
                if label[..label.len() - text.len()].trim().is_empty() {
                    return None;
                }
                return text.strip_prefix("](")?.split_once(')');
            }
            b']' if text.starts_with("](") => return None,
            b']' => {
                depth -= 1;
                text = &text[1..];
            }
            _ => text = &text[1..],
        }
    }
}

fn inline_links(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || loop {
        text = &text[text.find(['`', '[', '!', '\\', '<'])?..];
        match text.as_bytes()[0] {
            0x60 => text = after_code_span(text),
            b'\\' if text.as_bytes().get(1).is_some_and(u8::is_ascii_punctuation) => {
                text = &text[2..];
            }
            b'!' if text.starts_with("![") => text = &text[2..],
            b'<' if text.starts_with("<!--") => {
                text = text.split_once("-->").map_or("", |(_, rest)| rest);
            }
            b'[' => {
                text = &text[1..];
                let Some((target, rest)) = link_target(text) else {
                    continue;
                };
                text = rest;
                let target = target.trim();
                return Some(target.strip_prefix("./").unwrap_or(target));
            }
            _ => text = &text[1..],
        }
    })
}

fn verify(dir: &Path, issues: &mut Vec<MapIssue>) {
    let index_path = dir.join("README.md");
    let mut links = BTreeMap::<String, bool>::new();
    if let Some(text) = read(&index_path, "README.md", issues) {
        let sections: Vec<_> = headings(&text)
            .filter(|(_, level, _)| *level == 2)
            .collect();
        if !sections.iter().map(|(_, _, name)| *name).eq(INDEX) {
            flag(
                issues,
                "README.md",
                "expected the five index headings in order",
            );
        }
        if let Some((start, _, _)) = sections.iter().find(|(_, _, name)| *name == "Features") {
            let stop = sections
                .iter()
                .find(|(line, _, _)| line > start)
                .map(|(line, _, _)| *line);
            let mut markdown = String::new();
            let mut previous = *start;
            for (line, content) in markdown_lines(&text).filter(|(line, _)| line > start) {
                if stop.is_some_and(|stop| line >= stop) {
                    break;
                }
                if line - previous > 1 {
                    markdown.push('\n');
                }
                markdown.push_str(content.trim_end());
                markdown.push('\n');
                previous = line;
            }
            for name in markdown.split("\n\n").flat_map(inline_links) {
                if name.ends_with(".md")
                    && !name.contains(['/', '\\', '\n'])
                    && links.insert(name.into(), false).is_some()
                {
                    flag(
                        issues,
                        "README.md",
                        format!("duplicate feature link: {name}"),
                    );
                }
            }
        }
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            flag(
                issues,
                "README.md",
                format!("cannot list feature map: {error}"),
            );
            return;
        }
    };
    let mut features = BTreeSet::new();
    for entry in entries {
        match entry {
            Ok(entry) => {
                let file = entry.file_name().to_string_lossy().into_owned();
                if file.ends_with(".md") && file != "README.md" {
                    features.insert(file);
                }
            }
            Err(error) => flag(
                issues,
                "README.md",
                format!("cannot read feature entry: {error}"),
            ),
        }
    }
    if features.is_empty() {
        flag(issues, "README.md", "no feature entries");
    }
    for file in features {
        if let Some(found) = links.get_mut(&file) {
            *found = true;
        } else {
            flag(
                issues,
                &file,
                "feature must be listed exactly once in Features",
            );
        }
        if let Some(text) = read(&dir.join(&file), &file, issues) {
            verify_feature(&text, &file, issues);
        }
    }
    for (file, found) in links {
        if !found {
            flag(
                issues,
                "README.md",
                format!("feature link has no file: {file}"),
            );
        }
    }
}

fn verify_feature(text: &str, file: &str, issues: &mut Vec<MapIssue>) {
    let sections: Vec<_> = headings(text).filter(|(_, level, _)| *level <= 2).collect();
    match sections.as_slice() {
        [(title, 1, name), (first, 2, "Sub-features"), (_, 2, entry), (_, 2, driver), (_, 2, "Gotchas")]
            if !name.is_empty()
                && matches!(*entry, "How to get to it" | "How to get to it (user POV)")
                && driver
                    .strip_prefix("Driving it with ")
                    .is_some_and(|s| !s.trim().is_empty()) =>
        {
            let lines = text.lines().skip(title + 1).take(first - title - 1);
            let mut in_paragraph = false;
            let mut paragraphs = 0;
            for line in lines {
                let text = line.trim();
                if text.is_empty() {
                    in_paragraph = false;
                } else if !in_paragraph {
                    paragraphs += 1;
                    in_paragraph = true;
                }
            }
            if paragraphs != 1 {
                flag(issues, file, "expected one introduction paragraph");
            }
        }
        _ => flag(
            issues,
            file,
            "expected H1 and the four feature headings in order",
        ),
    }
}

fn repro(path: &Path, issues: &mut Vec<MapIssue>) {
    let file = path
        .file_name()
        .and_then(|p| p.to_str())
        .unwrap_or("feature-map");
    let Some(text) = read(path, file, issues) else {
        return;
    };
    let mut feature = None;
    let mut sections = Vec::new();
    let mut seen = false;
    let close = |feature, sections: &mut Vec<&str>, issues: &mut Vec<MapIssue>| {
        if let Some(name) = feature {
            if sections.as_slice() != REPRO {
                flag(
                    issues,
                    file,
                    format!("{name}: expected the seven repro headings in order"),
                );
            }
        }
        sections.clear();
    };
    for (_, level, name) in headings(&text) {
        match level {
            1..=3 => {
                close(feature.take(), &mut sections, issues);
                if level == 3 {
                    seen = true;
                    feature = Some(name);
                }
            }
            4 if feature.is_some() => sections.push(name),
            4 => flag(issues, file, "repro section outside a feature"),
            _ => {}
        }
    }
    close(feature, &mut sections, issues);
    if !seen {
        flag(issues, file, "no repro features");
    }
}
