use super::{files, normalized_bytes, sha, text_hash, Unit};
use regex::Regex;
use std::{collections::BTreeMap, path::Path, sync::LazyLock};

fn slug(text: &str, label: bool) -> String {
    static LINKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\([^)]*\)").unwrap());
    static WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new("[^a-z0-9]+").unwrap());
    let text = LINKS.replace_all(text, "$1");
    let text = if label {
        text.replace(['`', '*'], "")
    } else {
        text.replace(['`', '*', '_'], "")
    }
    .to_ascii_lowercase();
    let text = WORDS.replace_all(&text, "-");
    let text = text.trim_matches('-');
    if label {
        text.split('-').take(5).collect::<Vec<_>>().join("-")
    } else {
        text.into()
    }
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let n = line.bytes().take_while(|c| *c == b'#').count();
    if (1..=6).contains(&n) && line.as_bytes().get(n) == Some(&b' ') {
        Some((n, line[n..].trim()))
    } else {
        None
    }
}

fn numbered(line: &str) -> Option<&str> {
    let n = line.bytes().take_while(u8::is_ascii_digit).count();
    if n > 0 && line.get(n..)?.starts_with(". ") {
        Some(&line[..n])
    } else {
        None
    }
}

fn bullet(line: &str) -> bool {
    line.starts_with("- ") || line.starts_with("* ")
}

fn label(line: &str) -> Option<(&str, bool)> {
    let text = if bullet(line) { &line[2..] } else { line };
    let text = text.strip_prefix("**")?;
    let (name, rest) = text.split_once("**")?;
    Some((name, rest.trim().is_empty()))
}

fn content(text: &str) -> Vec<&str> {
    let mut lines: Vec<_> = text.lines().collect();
    if lines.first() == Some(&"---") {
        if let Some(n) = lines.iter().skip(1).position(|l| *l == "---") {
            lines.drain(..n + 2);
        }
    }
    lines
}

#[derive(Clone, Copy)]
enum Kind {
    Heading,
    Number,
    Label,
    Bullet,
    Fence,
    Plain,
}
struct Block {
    start: usize,
    end: usize,
    kind: Kind,
}

fn blocks(lines: &[&str]) -> Vec<Block> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim().is_empty() {
            i += 1;
            continue;
        }
        let start = i;
        let kind = if lines[i].starts_with("```") {
            Kind::Fence
        } else if heading(lines[i]).is_some() {
            Kind::Heading
        } else if numbered(lines[i]).is_some() {
            Kind::Number
        } else if label(lines[i]).is_some() {
            Kind::Label
        } else if bullet(lines[i]) {
            Kind::Bullet
        } else {
            Kind::Plain
        };
        i += 1;
        match kind {
            Kind::Heading => (),
            Kind::Fence => {
                while i < lines.len() {
                    let close = lines[i].starts_with("```");
                    i += 1;
                    if close {
                        break;
                    }
                }
            }
            _ => {
                while i < lines.len() {
                    if lines[i].trim().is_empty() {
                        let next = (i + 1..lines.len()).find(|j| !lines[*j].trim().is_empty());
                        if matches!(kind, Kind::Number | Kind::Bullet | Kind::Label)
                            && next.is_some_and(|j| lines[j].starts_with([' ', '\t']))
                        {
                            i = next.unwrap();
                        } else {
                            break;
                        }
                    }
                    if heading(lines[i]).is_some()
                        || numbered(lines[i]).is_some()
                        || bullet(lines[i])
                        || lines[i].starts_with("```")
                        || label(lines[i]).is_some()
                    {
                        break;
                    }
                    i += 1;
                }
            }
        }
        out.push(Block {
            start,
            end: i,
            kind,
        });
    }
    out
}

fn add(out: &mut BTreeMap<String, String>, id: String, lines: &[&str]) {
    let text = lines.join("\n");
    let text = text.trim_matches('\n');
    out.entry(id)
        .and_modify(|s| {
            s.push('\n');
            s.push_str(text);
        })
        .or_insert_with(|| text.to_string());
}

fn sections(
    out: &mut BTreeMap<String, String>,
    id: &str,
    lines: &[&str],
    package: bool,
    section_file: bool,
) {
    let mut parent = String::new();
    let mut seen = std::collections::BTreeSet::new();
    for (i, line) in lines.iter().enumerate() {
        let Some((level, title)) = heading(line) else {
            continue;
        };
        if level != 2 && level != 3 {
            continue;
        }
        let name = slug(title, false);
        if level == 2 {
            parent = name.clone();
        }
        let suffix = if package && level == 3 && !parent.is_empty() {
            format!("{parent}.{name}")
        } else {
            name
        };
        let end = (i + 1..lines.len())
            .find(|j| heading(lines[*j]).is_some_and(|(n, _)| n <= level))
            .unwrap_or(lines.len());
        let unit = format!("{id}#{suffix}");
        if !seen.insert(unit.clone()) || !out.contains_key(&unit) {
            add(out, unit, &lines[i..end]);
        }
    }
    if section_file {
        let bs = blocks(lines);
        let mut h2 = None;
        for (i, b) in bs.iter().enumerate() {
            if let Some((2, title)) = heading(lines[b.start]) {
                h2 = Some(slug(title, false));
            }
            if let (Some(h2), Some((name, only))) = (&h2, label(lines[b.start])) {
                if only
                    && bs.get(i + 1).is_some_and(|next| {
                        bullet(lines[next.start]) || label(lines[next.start]).is_some()
                    })
                {
                    continue;
                }
                add(
                    out,
                    format!("{id}#{h2}.{}", slug(name, true)),
                    &lines[b.start..b.end],
                );
            }
        }
    }
}

fn playbook(out: &mut BTreeMap<String, String>, id: &str, lines: &[&str]) {
    let bs = blocks(lines);
    let lead_end = if bs.first().is_some_and(|b| matches!(b.kind, Kind::Heading)) {
        if bs
            .get(1)
            .is_some_and(|b| matches!(b.kind, Kind::Plain | Kind::Label))
        {
            bs[1].end
        } else {
            bs[0].end
        }
    } else {
        bs.first().map(|b| b.end).unwrap_or(0)
    };
    add(out, id.into(), &lines[..lead_end]);
    let mut previous = id.to_string();
    let mut note = 0;
    let mut code = 0;
    let mut i = 0;
    while i < bs.len() {
        let b = &bs[i];
        if b.start < lead_end {
            i += 1;
            continue;
        }
        let suffix = match b.kind {
            Kind::Number => Some(numbered(lines[b.start]).unwrap().to_string()),
            Kind::Label => {
                let (name, only) = label(lines[b.start]).unwrap();
                if only
                    && bs.get(i + 1).is_some_and(|n| {
                        numbered(lines[n.start]).is_some() || label(lines[n.start]).is_some()
                    })
                {
                    None
                } else {
                    Some(slug(name, true))
                }
            }
            Kind::Fence => {
                code += 1;
                Some(format!("code-{code}"))
            }
            Kind::Plain => {
                note += 1;
                Some(format!("note-{note}"))
            }
            Kind::Heading => {
                if bs.get(i + 1).is_some_and(|n| matches!(n.kind, Kind::Plain)) {
                    let next = &bs[i + 1];
                    let key = format!("{id}#{}", slug(heading(lines[b.start]).unwrap().1, false));
                    add(out, key.clone(), &lines[b.start..next.end]);
                    previous = key;
                    i += 2;
                    continue;
                }
                None
            }
            Kind::Bullet => {
                add(out, previous.clone(), &lines[b.start..b.end]);
                None
            }
        };
        if let Some(suffix) = suffix {
            previous = format!("{id}#{suffix}");
            add(out, previous.clone(), &lines[b.start..b.end]);
        }
        i += 1;
    }
    sections(out, id, lines, false, false);
}

fn file_id(path: &str) -> String {
    let p: Vec<_> = path.split('/').collect();
    if p.len() >= 3 && p[0] == "skills" {
        if p[1] == "poteto-mode" && p.get(2) == Some(&"playbooks") && p.len() == 4 {
            return format!("playbook:{}", p[3].trim_end_matches(".md"));
        }
        if p.len() == 3 && p[2] == "SKILL.md" {
            return if let Some(name) = p[1].strip_prefix("principle-") {
                format!("principle:{name}")
            } else {
                format!("skill:{}", p[1])
            };
        }
        return format!("skill:{}/{}", p[1], p[2..].join("/"));
    }
    if p.len() >= 3 && p[0] == "automations" {
        if p.len() == 5 && p[2] == "skills" && p[4] == "SKILL.md" {
            return format!("automation:{}/{}", p[1], p[3]);
        }
        return format!("automation:{}/{}", p[1], p[2..].join("/"));
    }
    if p.len() == 3 && p[0] == "docs" && p[1] == "guide" && path.ends_with(".md") {
        return format!("guide:{}", p[2].trim_end_matches(".md"));
    }
    if p.len() == 2 && p[0] == "agents" {
        return format!("agent:{}", p[1].trim_end_matches(".md"));
    }
    format!("package:{path}")
}

pub fn enumerate(root: &Path) -> Result<Vec<Unit>, String> {
    let all = files(root)?;
    let mut out = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    for (path, raw) in &all {
        if path == "SOURCE.json" {
            continue;
        }
        let id = file_id(path);
        let parts: Vec<_> = path.split('/').collect();
        let directory_tree = path.starts_with("skills/statechart/scripts/")
            || path.starts_with("skills/poteto-mode/scripts/watch-pr/");
        if parts.len() >= 4 && parts[0] == "skills" && matches!(parts[2], "references" | "scripts")
        {
            let direct = parts[..4].join("/");
            if parts.len() > 4 {
                directory_hash(&all, &direct, &file_id(&direct), &mut hashes);
            }
        }
        if parts.len() >= 3 && parts[0] == "automations" {
            directory_hash(
                &all,
                &parts[..2].join("/"),
                &format!("automation:{}", parts[1]),
                &mut hashes,
            );
        }
        let direct_statechart = parts.len() == 4 && path.starts_with("skills/statechart/scripts/");
        if !directory_tree || direct_statechart {
            if path.ends_with(".md") {
                let text =
                    String::from_utf8(normalized_bytes(raw)).map_err(|e| format!("{path}: {e}"))?;
                let lines = content(&text);
                let section_file = id.starts_with("guide:") || id == "skill:poteto-mode";
                let package = path == "README.md" || path.starts_with("docs/harness/");
                if id.starts_with("playbook:") {
                    playbook(&mut out, &id, &lines);
                } else {
                    let end = if section_file || package {
                        lines
                            .iter()
                            .position(|l| heading(l).is_some_and(|(n, _)| n == 2))
                            .unwrap_or(lines.len())
                    } else {
                        lines.len()
                    };
                    add(&mut out, id.clone(), &lines[..end]);
                    sections(&mut out, &id, &lines, package, section_file);
                }
            } else {
                hashes.insert(id.clone(), sha(&normalized_bytes(raw)));
            }
        } else if path.ends_with(".md") {
            let text =
                String::from_utf8(normalized_bytes(raw)).map_err(|e| format!("{path}: {e}"))?;
            sections(&mut out, &id, &content(&text), false, false);
        }
    }
    for dir in [
        "skills/statechart/scripts",
        "skills/poteto-mode/scripts/watch-pr",
    ] {
        if all.keys().any(|p| p.starts_with(&format!("{dir}/"))) {
            directory_hash(&all, dir, &format!("{}/**", file_id(dir)), &mut hashes);
        }
    }
    for (id, text) in out {
        hashes.insert(id, text_hash(text.trim_matches('\n')));
    }
    Ok(hashes
        .into_iter()
        .map(|(id, text_hash)| Unit { id, text_hash })
        .collect())
}

fn directory_hash(
    all: &BTreeMap<String, Vec<u8>>,
    dir: &str,
    id: &str,
    hashes: &mut BTreeMap<String, String>,
) {
    let prefix = format!("{dir}/");
    let text = all
        .iter()
        .filter_map(|(path, raw)| {
            path.strip_prefix(&prefix)
                .map(|relative| format!("{relative} {}", sha(&normalized_bytes(raw))))
        })
        .collect::<Vec<_>>()
        .join("\n");
    hashes.insert(id.into(), sha(text.as_bytes()));
}
