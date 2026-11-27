use regex::Regex;
use serde_json::{Map, Value};
use std::{collections::BTreeMap, sync::LazyLock};

fn approved_owner(id: &str) -> Option<&'static str> {
    Some(match id {
        "PM-19" | "SK-25" | "SK-40" | "SK-51" | "GD-74" | "GD-75" | "GD-76" | "GD-79"
        | "PL-032" | "PL-033" | "PL-139" | "PO-09" | "PO-46" | "PO-47" | "PO-102"
        | "PO-103" | "PO-139" | "PO-146" => "evolve-loop",
        "AU-01" | "AU-02" | "AU-04" | "AU-07" | "PO-104" => "modes-live",
        "PL-037" | "PL-062" | "PL-069" | "PL-154" | "PL-159" | "PL-164" | "PR-24"
        | "GD-55" | "GD-56" => "worktrees-fu",
        "SK-09" | "GD-26" => "race-dispatch",
        "SK-56" | "PO-80" => "why-sources",
        "PL-034" | "PO-12" | "PO-111" => "ab-run",
        "SK-46" | "GD-53" => "formal-template",
        "PO-55" => "workspace-split",
        "PO-59" => "comment-purge",
        _ => return None,
    })
}

fn is_deferral_ruling(ruling: &str) -> bool {
    matches!(ruling, "PB-51" | "PB-52")
}

fn fence(line: &str) -> Option<(char, usize, &str)> {
    let marker = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let width = line.bytes().take_while(|&byte| byte == marker as u8).count();
    (width >= 3).then(|| (marker, width, &line[width..]))
}

fn atx_heading(line: &str) -> Option<(usize, &str)> {
    let body = line.trim_start_matches('#');
    let level = line.len() - body.len();
    if !(1..=6).contains(&level) || !(body.is_empty() || body.starts_with([' ', '\t'])) {
        return None;
    }
    let title = body.trim();
    let prefix = title.trim_end_matches('#');
    let title = if prefix.is_empty() || prefix.ends_with([' ', '\t']) {
        prefix.trim_end()
    } else {
        title
    };
    Some((level, title))
}

fn setext_level(line: &str) -> Option<usize> {
    let first = *line.as_bytes().first()?;
    if !line.bytes().all(|byte| byte == first) {
        return None;
    }
    match first {
        b'=' => Some(1),
        b'-' => Some(2),
        _ => None,
    }
}

fn paragraph_line(line: &str) -> bool {
    !line.is_empty()
        && !line.contains('|')
        && !line.starts_with(['>', '<'])
        && !["- ", "+ ", "* "]
            .iter()
            .any(|prefix| line.starts_with(prefix))
        && !line.split_ascii_whitespace().next().is_some_and(|word| {
            word.strip_suffix(['.', ')']).is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
            })
        })
}

pub(super) fn readiness_sections(readiness: &str) -> BTreeMap<&str, Vec<&str>> {
    let mut sections: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let mut section = None;
    let mut paragraph = None;
    let mut open_fence = None;
    let mut html_end = None;
    let mut html_containers = Vec::new();
    for raw in readiness.lines() {
        let line = raw.trim_start_matches(' ');
        let top_level = raw.len() - line.len() <= 3 && !line.starts_with('\t');
        let line = line.trim_end();
        let visible = if let Some(end) = html_end {
            if line.to_ascii_lowercase().contains(end) {
                html_end = None;
            }
            ""
        } else if let Some((marker, width)) = open_fence {
            if top_level
                && fence(line).is_some_and(|(c, n, rest)| c == marker && n >= width && rest.is_empty())
            {
                open_fence = None;
            }
            ""
        } else if let Some((marker, width, _)) =
            fence(line).filter(|(c, _, info)| top_level && (*c == '~' || !info.contains('`')))
        {
            open_fence = Some((marker, width));
            ""
        } else if let Some(end) =
            html_block_end(line).filter(|_| top_level || !html_containers.is_empty())
        {
            if !line.to_ascii_lowercase().contains(end) {
                html_end = Some(end);
            }
            ""
        } else if html_container_line(line, top_level, &mut html_containers) || !top_level {
            ""
        } else {
            line
        };
        let setext = setext_level(visible);
        let underline = setext.zip(paragraph);
        let heading = atx_heading(visible).or_else(|| {
            let (level, (title, start)) = underline?;
            if let Some(body) = section.and_then(|title| sections.get_mut(title)) {
                body.truncate(start);
            }
            Some((level, title))
        });
        let mut index = 0;
        if let Some((level @ (1 | 2), title)) = heading {
            section = (level == 2).then_some(title);
            if let Some(title) = section {
                sections.entry(title).or_default().push("");
            }
        } else if let Some(title) = section {
            let body = sections.entry(title).or_default();
            index = body.len();
            body.push(if heading.is_none() { visible } else { "" });
        }
        paragraph = (heading.is_none() && setext.is_none() && paragraph_line(visible))
            .then(|| paragraph.map_or((visible, index), |(_, start)| ("", start)));
    }
    sections
}

fn html_block_end(line: &str) -> Option<&'static str> {
    if line.starts_with("<!--") {
        return Some("-->");
    }
    let tag = line.strip_prefix('<')?.to_ascii_lowercase();
    for (name, end) in [
        ("pre", "</pre>"),
        ("script", "</script>"),
        ("style", "</style>"),
        ("textarea", "</textarea>"),
    ] {
        if tag
            .strip_prefix(name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t', '>']))
        {
            return Some(end);
        }
    }
    None
}

fn html_container_line<'a>(line: &'a str, top_level: bool, containers: &mut Vec<&'a str>) -> bool {
    static TAG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<(/?)([a-z][a-z0-9-]*)(?:[ \t]+(?:[^<>"']|"[^"]*"|'[^']*')*)?/?>"#)
            .expect("HTML tag pattern")
    });
    if containers.is_empty() && !(top_level && line.starts_with('<')) {
        return false;
    }
    let mut tags = TAG.captures_iter(line).peekable();
    if containers.is_empty() && tags.peek().is_none_or(|tag| tag.get(0).unwrap().start() != 0) {
        return false;
    }
    for tag in tags {
        let name = tag.get(2).unwrap().as_str();
        if &tag[1] == "/" {
            if let Some(index) = containers
                .iter()
                .rposition(|open| open.eq_ignore_ascii_case(name))
            {
                containers.truncate(index);
            }
        } else if !matches!(
            name.to_ascii_lowercase().as_str(),
            "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta"
                | "param" | "source" | "track" | "wbr"
        ) {
            containers.push(name);
        }
    }
    true
}

fn table_cells(line: &str) -> Option<Vec<&str>> {
    if !line.contains('|') || line.starts_with(['#', '>', '<']) {
        return None;
    }
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').unwrap_or(line);
    Some(line.split('|').map(str::trim).collect())
}

fn separator(cells: Vec<&str>) -> bool {
    cells.len() == 4
        && cells.into_iter().all(|cell| {
            let dashes = cell.strip_prefix(':').unwrap_or(cell);
            let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
            !dashes.is_empty() && dashes.bytes().all(|byte| byte == b'-')
        })
}

pub(super) fn readiness_rows<'a>(section: &[&'a str]) -> BTreeMap<&'a str, Option<[&'a str; 3]>> {
    let mut rows = BTreeMap::new();
    let mut lines = section.iter().copied().peekable();
    while let Some(line) = lines.next() {
        if table_cells(line).as_deref() != Some(&["Row", "Owner", "Release", "Ruling"])
            || !lines
                .peek()
                .and_then(|line| table_cells(line))
                .is_some_and(separator)
        {
            continue;
        }
        lines.next();
        while let Some(cells) = lines.peek().and_then(|line| table_cells(line)) {
            lines.next();
            let unquote = |cell: &'a str| {
                cell.strip_prefix('`')
                    .and_then(|inner| inner.strip_suffix('`'))
                    .unwrap_or(cell)
            };
            let id = unquote(cells[0]);
            let record = <[&str; 3]>::try_from(&cells[1..])
                .ok()
                .map(|row| row.map(unquote));
            rows.entry(id)
                .and_modify(|previous| *previous = None)
                .or_insert(record);
        }
    }
    rows
}

pub(super) fn check_deferral(
    id: &str,
    owner: &str,
    row: &Map<String, Value>,
    rulings: &[&str],
    record: Option<[&str; 3]>,
) -> Option<String> {
    let ruling = row.get("ruling").and_then(Value::as_str).unwrap_or("");
    if approved_owner(id) != Some(owner)
        || row.get("release").and_then(Value::as_str) != Some("3.1")
        || !is_deferral_ruling(ruling)
        || !rulings.contains(&ruling)
    {
        return Some(format!(
            "{id}: planned at release without the approved 3.1 owner, release and ruling"
        ));
    }

    if record == Some([owner, "3.1", ruling]) {
        None
    } else {
        Some(format!(
            "{id}: release readiness needs one Planned (3.1) row for {owner} and {ruling}"
        ))
    }
}
