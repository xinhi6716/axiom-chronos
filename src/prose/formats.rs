use super::{
    style::{is_sha, sha, words},
    text::*,
    Hit,
};

fn regenerating_command(text: &str) -> bool {
    inline_code(text).into_iter().any(|(_, code)| {
        rx!(r"^(?:\$\s+)?(?:(?:cargo|git|rg|find|tree|wc|ls|just|make|axiom|python[3]?|powershell|sh|bash|Get-ChildItem|Measure-Object)(?:\s+\S|$)|\./[^\s]+)").is_match(code)
    })
}

pub(super) fn docs(doc: &Markdown<'_>, out: &mut Vec<Hit>) {
    let mode = match doc.modes.as_slice() {
        [(_, mode @ ("reference" | "explanation" | "tutorial" | "how-to"))] => Some(*mode),
        _ => {
            let line = doc.modes.first().map_or(1, |&(line, _)| line);
            hit(
                out,
                "docs-mode",
                line,
                doc.lines.get(line - 1).copied().unwrap_or(""),
            );
            None
        }
    };
    if matches!(mode, Some("reference" | "explanation")) {
        for &(line, raw) in &doc.prose {
            if numbered(raw) {
                hit(out, "docs-procedure", line, raw);
            }
        }
    }
    let paragraphs: Vec<_> = doc
        .paragraphs()
        .into_iter()
        .map(|para| {
            let proof = para.iter().any(|(_, raw)| regenerating_command(raw));
            (para, proof)
        })
        .collect();
    for (i, &(para, proof)) in paragraphs.iter().enumerate() {
        if proof || i > 0 && paragraphs[i - 1].1 {
            continue;
        }
        for &(line, raw) in para {
            if rx!(r"(?i)\b\d[\d,]*\s+(?:tests?|files?|rows?|units?|modules?|skills?|commands?|lines?|crates?)\b").is_match(&visible(raw)) {
                hit(out, "docs-count-proof", line, raw);
            }
        }
    }
    for fence in &doc.fences {
        let tree = fence
            .body
            .iter()
            .any(|line| rx!(r"[├└]──|(?:\+|\\)--\s+").is_match(line));
        if tree
            && !paragraphs
                .iter()
                .rev()
                .find(|(para, _)| para[0].0 < fence.line)
                .is_some_and(|(_, proof)| *proof)
        {
            hit(
                out,
                "docs-tree-proof",
                fence.line,
                doc.lines[fence.line - 1],
            );
        }
        if !matches!(fence.info.to_ascii_lowercase().as_str(), "yaml" | "yml") && !tree {
            for (i, raw) in fence.body.iter().enumerate() {
                if raw.starts_with(' ') && !raw.trim().is_empty() {
                    hit(out, "docs-snippet-indent", fence.line + i + 1, raw);
                }
            }
        }
    }
}

pub(super) fn pr_body(doc: &Markdown<'_>, out: &mut Vec<Hit>) {
    let intro = doc
        .prose
        .iter()
        .take_while(|(_, raw)| !raw.trim_start().starts_with('#'));
    let mut count = 0;
    for &(line, raw) in intro {
        count += words(&visible(raw));
        if count > 200 {
            hit(out, "pr-length", line, raw);
            break;
        }
    }
    let mut hashes = 0;
    let mut rows = None::<usize>;
    let mut last = 0;
    for &(line, raw) in &doc.prose {
        let count = sha()
            .find_iter(&visible(raw))
            .filter(|m| is_sha(m.as_str()))
            .count();
        if hashes < 3 && hashes + count >= 3 {
            hit(out, "pr-sha-list", line, raw);
        }
        hashes += count;
        let bar = raw.trim().starts_with('|');
        if line != last + 1 || !bar {
            rows = None;
        }
        if bar && rx!(r"^\s*\|(?:\s*:?-+:?\s*\|)+\s*$").is_match(raw) {
            rows = Some(0);
        } else if let Some(n) = rows.as_mut() {
            *n += 1;
            if *n == 11 {
                hit(out, "pr-table", line, raw);
            }
        }
        last = line;
    }
}

#[derive(PartialEq, Eq)]
struct ForgeLink<'a> {
    repo: &'a str,
    kind: &'a str,
    number: &'a str,
}

fn forge_link(url: &str) -> Option<ForgeLink<'_>> {
    let pattern = rx!(
        r"(?i)^https://github\.com/([a-z0-9_.-]+/[a-z0-9_.-]+)/(pull|issues)/([1-9][0-9]*)(?:[?#][^\s]*)?/?$"
    );
    let m = pattern.captures(url)?;
    Some(ForgeLink {
        repo: m.get(1)?.as_str(),
        kind: m.get(2)?.as_str(),
        number: m.get(3)?.as_str(),
    })
}

fn conforms<'a>(url: &'a str, repo: Option<&str>) -> Option<ForgeLink<'a>> {
    forge_link(url).filter(|link| repo.is_none_or(|repo| link.repo.eq_ignore_ascii_case(repo)))
}

pub(super) fn reply_links(doc: &Markdown<'_>, repo: Option<&str>, out: &mut Vec<Hit>) {
    let candidate = rx!(r"(?i)(?:\b(?:pr|pull request|issue)\s*#?\s*|#)([1-9][0-9]*)\b");
    let like_forge = rx!(
        r"(?i)(?:^|/)github\.com/[^/]+/[^/]+/(?:pull|pulls|issue|issues)(?:/|$)|^www\.github\.com/[^/]+/[^/]+/(?:pull|pulls|issue|issues)(?:/|$)"
    );
    for &(line, raw) in &doc.prose {
        let raw = mask(raw, inline_code(raw).into_iter().map(|(range, _)| range));
        let plain = visible(&raw);
        for span in sentence_ranges(&plain) {
            let sentence = &raw[span.clone()];
            let text = &plain[span];
            let urls: Vec<_> = urls()
                .find_iter(sentence)
                .map(|m| trim_destination(m.as_str()))
                .collect();
            if urls
                .iter()
                .any(|url| like_forge.is_match(url) && conforms(url, repo).is_none())
            {
                hit(out, "pr-link", line, sentence);
            }
            for m in candidate.captures_iter(text) {
                let reference = m.get(0).unwrap();
                let number = &m[1];
                let lower = reference.as_str().to_ascii_lowercase();
                let kind = if lower.starts_with("issue") {
                    Some("issues")
                } else if lower.starts_with("pr") || lower.starts_with("pull request") {
                    Some("pull")
                } else {
                    None
                };
                let attached = links().captures_iter(sentence).find(|m| {
                    m.get(1).is_some_and(|label| {
                        label.start() <= reference.start() && label.end() >= reference.end()
                    })
                });
                let matches_reference = |url: &str| {
                    conforms(url, repo).is_some_and(|link| {
                        link.number == number && kind.is_none_or(|kind| link.kind == kind)
                    })
                };
                let valid = if let Some(attached) = attached {
                    attached
                        .get(2)
                        .is_some_and(|m| matches_reference(m.as_str()))
                } else {
                    urls.iter().any(|url| matches_reference(url))
                };
                if !valid {
                    hit(out, "pr-link", line, sentence);
                }
            }
        }
    }
}
