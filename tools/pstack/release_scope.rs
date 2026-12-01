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
        "PO-116" | "PO-131" | "PO-141" => "arch-live-3-1",
        "GD-18" | "GD-23" | "GD-24" | "GD-29" | "GD-42" | "GD-46" | "GD-83"
            | "PL-022" | "PL-027" | "PL-029" | "PL-035" | "PL-049" | "PL-055" | "PL-083"
            | "PL-126" | "PM-04" | "PM-09" | "PM-12" | "PM-13" | "PO-03" | "PO-35"
            | "PO-40" | "PO-41" | "PO-60" | "PO-63" | "PO-82" | "PO-83" | "PR-03"
            | "PR-08" | "PR-09" | "PR-13" | "PR-21" | "SK-01" | "SK-03" | "SK-04"
            | "SK-06" | "SK-11" | "SK-21" | "SK-38" | "SK-48" | "SK-54" => "briefs-3-1",
        "PO-10" | "PO-65" | "PO-69" => "capture-harness-3-1",
        "PO-48" | "PO-81" | "PO-99" => "core-session-3-1",
        "PM-08" | "PO-77" => "council-3-1",
        "PO-130" => "council-followup-3-1",
        "GD-25" | "GD-28" | "GD-85" | "PL-099" | "PL-100" | "PL-166" | "PO-11"
            | "PR-05" | "SK-02" | "SK-07" | "SK-08" => "design-arms-3-1",
        "PO-136" => "desk-gates-3-1",
        "PM-18" | "PM-40" | "PO-140" => "evolve-loop",
        "GD-54" | "PO-19" | "PO-73" | "PO-74" | "SK-35" => "formal-verify-3-1",
        "GD-52" | "PO-08" | "SK-34" => "modes-live",
        "PO-112" | "PO-87" => "orch-core-3-1",
        "PL-157" | "PO-92" | "PO-93" | "PL-138" | "SK-43" => "playbook-router-3-1",
        "PO-135" | "PO-26" | "PO-27" => "proof-receipts-3-1",
        "GD-02" | "PK-03" => "pstack-drift-guard-3-1",
        "AG-01" | "GD-27" | "GD-43" | "GD-63" | "PK-02" | "PL-005" | "PL-025"
            | "PL-028" | "PL-088" | "PM-29" | "PO-07" | "PO-22" | "PO-25" | "PO-39"
            | "PO-61" | "PO-64" | "SK-18" | "SK-23" | "SK-39" | "SK-57" => "pstack-gates-3-1",
        "PO-137" | "PO-96" => "pstack-skills-3-1",
        "PM-07" => "race-dispatch",
        "PL-007" | "PL-013" | "PM-43" => "registry-3-1",
        "PL-018" | "PL-070" | "PL-073" | "PL-098" | "PL-120" | "PM-11" | "PM-16" => "release-3-1",
        "PO-118" | "PO-132" | "PO-36" => "slop-lint-3-1",
        "PK-06" | "PL-046" | "PL-048" | "PL-076" | "PL-167" | "PM-25" | "PM-32"
            | "PO-02" | "PO-06" | "PO-34" => "supervise-3-1",
        "AU-03" | "AU-05" | "AU-06" | "GD-50" | "PO-138" | "PO-42" | "PO-72"
            | "SK-33" => "verify-harness-3-1",
        "PO-67" => "watch-3-1",
        "SK-12" | "SK-13" | "SK-58" => "why-sources",
        "PO-57" => "ab-run",
        "GD-30" | "GD-31" | "GD-35" | "GD-36" | "PL-011" | "PL-056" | "PL-084"
            | "SK-10" => "accept-gate-3-1",
        "PO-113" | "PO-114" | "PO-115" | "PO-123" | "PO-125" | "PO-126" | "PO-127"
            | "PO-17" => "arch-3-1",
        "PL-066" | "PM-27" | "SK-05" => "briefs-3-1",
        "GD-22" | "GD-73" | "GD-82" | "PL-110" | "PM-24" | "PR-12" | "SK-26" => "core-session-3-1",
        "PR-06" => "council-3-1",
        "PM-03" => "orch-core-3-1",
        "PL-008" | "PL-026" | "SK-24" => "registry-3-1",
        "SK-14" => "scheduler-3-1",
        "GD-21" | "PM-30" => "supervise-3-1",
        "PL-119" => "worktrees-fu",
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
