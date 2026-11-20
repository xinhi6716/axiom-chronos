use super::{text::*, Hit, Profile};

const VOCABULARY: &str = "additionally|crucial|delve|enduring|enhance|fostering|garner|interplay|intricate|landscape|pivotal|showcase|tapestry|testament|underscore|vibrant";

fn vocabulary(text: &str) -> bool {
    let ordinary = VOCABULARY
        .split('|')
        .filter(|word| !matches!(*word, "landscape" | "tapestry"));
    rx!(r"\p{L}+")
        .find_iter(text)
        .any(|m| ordinary.clone().any(|word| word == m.as_str()))
        || rx!(r"\b(?:\w+ landscape|tapestry of)\b").is_match(text)
            && !rx!(
                r"\b(?:painted landscape|natural landscape|woven tapestry|landscape painting)\b"
            )
            .is_match(text)
}

pub(super) fn imperative(text: &str) -> bool {
    let text = rx!(r"(?i)^[\s>*+-]*(?:\d+[.)]\s*)?(?:(?:if|when|to) [^,]+,\s*|(?:first|next|then|simply|quickly),?\s+)?")
        .replace(text, "");
    rx!(r"(?i)^(?:add|build|check|choose|click|close|compare|copy|create|delete|enter|find|follow|give|go|install|keep|load|make|move|open|pick|press|read|remove|replace|run|save|select|set|start|stop|type|use|wait|write)\b").is_match(&text)
}

pub(super) fn words(text: &str) -> usize {
    rx!(r"[\p{L}\p{N}]+(?:['’-][\p{L}\p{N}]+)*")
        .find_iter(text)
        .count()
}

pub(super) fn sha() -> &'static regex::Regex {
    rx!(r"(?i)\b[a-f0-9]{7,64}\b")
}

pub(super) fn is_sha(s: &str) -> bool {
    s.bytes().any(|b| b.is_ascii_digit()) && s.bytes().any(|b| b.is_ascii_alphabetic())
}

fn title_case(line: &str) -> bool {
    let Some(heading) = line.trim_start().strip_prefix('#') else {
        return false;
    };
    let heading = heading.trim_start_matches('#');
    if !heading.starts_with(' ') {
        return false;
    }
    let significant = rx!(r"\p{L}[\p{L}'-]*")
        .find_iter(heading)
        .map(|m| m.as_str())
        .filter(|w| w.chars().any(char::is_lowercase))
        .filter(|w| {
            !matches!(
                w.to_ascii_lowercase().as_str(),
                "a" | "an" | "the" | "of" | "to" | "and" | "in" | "for" | "on" | "or"
            )
        })
        .collect::<Vec<_>>();
    significant.len() > 1
        && significant
            .iter()
            .all(|w| w.starts_with(char::is_uppercase))
}

fn false_range(text: &str) -> bool {
    rx!(r"\b(?:everything|anything|topics|covers|ranging|ranges?)\b.{0,25}\bfrom\s+(\w+)\s+to\s+(\w+)")
        .captures_iter(text).any(|m| {
            let (a, b) = (&m[1], &m[2]);
            a != b && a.chars().all(char::is_alphabetic) && b.chars().all(char::is_alphabetic)
                && !rx!(r"^(?:zero|one|two|three|four|five|six|seven|eight|nine|ten|small|large|low|high|mild|severe|simple|complex|start|finish|beginning|end|monday|tuesday|wednesday|thursday|friday|saturday|sunday)$").is_match(a)
        })
}

fn english_lines(doc: &Markdown<'_>, out: &mut Vec<Hit>) {
    for &(line, raw) in &doc.prose {
        let plain = visible(raw);
        let lower = plain.to_lowercase();
        for (id, pattern) in [
            (
                "3",
                rx!(
                    r",\s+(?:thereby\s+)?(?:highlighting|ensuring|reflecting|showcasing|fostering)\b"
                ),
            ),
            (
                "5",
                rx!(
                    r"\b(?:experts (?:believe|say|suggest|agree)|industry reports suggest|some critics argue|observers (?:believe|say))\b"
                ),
            ),
            (
                "8",
                rx!(r"\b(?:serves as|stands as|boasts|features)\s+(?:a|an|the|[a-z]+)\b"),
            ),
            ("9", rx!(r"\bnot (?:just|only|merely)\b[^.!?;]*\bbut\b")),
            (
                "16",
                rx!(r"^\s*(?:(?:[-*+]|\d+\.)\s+)?\*\*[^*\n]+(?::\*\*|\*\*:)\s+"),
            ),
            (
                "20",
                rx!(
                    r"\b(?:i hope this helps|let me know if|of course!|certainly!|found the smoking gun)"
                ),
            ),
            (
                "22",
                rx!(r"\b(?:great question|you['’]re absolutely right|you are absolutely right)\b"),
            ),
            (
                "23",
                rx!(
                    r"\b(?:in order to|due to the fact that|it is important to note that|it['’]s important to remember that)\b"
                ),
            ),
            (
                "25",
                rx!(
                    r"\b(?:the future looks bright|in conclusion|to sum up|all in all|only time will tell)\b"
                ),
            ),
            (
                "26",
                rx!(
                    r"\b(?:substrate|wedge in|attack vector|locus|vantage|nexus|a primitive|test harness|api surface|bedrock|scaffolding|modality|paradigm|gold-plating|ratchet budget|budget ratchet|the ratchet|evacuate (?:the )?code|endgame|north star|flywheel)\b"
                ),
            ),
            (
                "29",
                rx!(
                    r"\b(?:is|are|was|were|be|been|being)\s+(?:\w+ly\s+)?(?:\w+ed|built|done|found|given|held|kept|made|run|sent|set|shown|taught|written)\s+by\b"
                ),
            ),
            (
                "30",
                rx!(
                    r"\b(?:significantly|substantially|dramatically|remarkably|seamlessly|effortlessly|runs quickly)\b"
                ),
            ),
            (
                "31",
                rx!(
                    r"\b(?:utiliz(?:e|es|ed|ing)|leverag(?:e|es|ed|ing)|facilitat(?:e|es|ed|ing)|numerous|in the event that)\b"
                ),
            ),
            (
                "33",
                rx!(
                    r"(?:→|⇒)|^\s*(?:parser|loader|user|client|server|worker|compiler|database|script)\s+(?:rejects|accepts|loads|checks|runs|reads|writes|fails|returns|opens|prints|saves|exits)\b"
                ),
            ),
            ("semicolon", rx!(r";")),
            ("slash", rx!(r"\p{L}/\p{L}")),
            ("plural-s", rx!(r"\b\w+\(s\)")),
            ("click-here", rx!(r"\bclick here\b")),
        ] {
            if pattern.is_match(&lower) {
                hit(out, id, line, raw);
            }
        }
        let clause_hedges = rx!(
            r"\b(?:could|might|may|potentially|possibly|perhaps|arguably|seemingly|apparently)\b"
        );
        let outline = plain.trim_start();
        let colon = rx!(r":\s+\S").is_match(&plain)
            && !rx!(r"(?i)^\s*(?:note|tip|warning|example|caution|important):\s").is_match(&plain);
        for (id, fired) in [
            ("7", vocabulary(&lower)),
            ("12", false_range(&lower)),
            (
                "13",
                plain.contains(['–', '—', '―'])
                    || plain.contains(" -- ")
                    || plain.contains(" - ") && !outline.starts_with("- "),
            ),
            ("14", colon),
            ("17", title_case(&plain)),
            (
                "18",
                (outline.starts_with(['#', '-', '*', '+']) || numbered(outline))
                    && rx!(r"[\u{1F300}-\u{1FAFF}\u{2600}-\u{27BF}]").is_match(outline),
            ),
            ("19", plain.contains(['‘', '’', '“', '”'])),
            (
                "24",
                lower
                    .split([',', '.', ';', ':', '!', '?'])
                    .any(|clause| clause_hedges.find_iter(clause).count() >= 2),
            ),
        ] {
            if fired {
                hit(out, id, line, raw);
            }
        }
    }
}

fn prose_sentences(doc: &Markdown<'_>, p: &Profile, out: &mut Vec<Hit>) {
    for paragraph in doc.paragraphs() {
        let raw = paragraph
            .iter()
            .map(|(_, raw)| *raw)
            .collect::<Vec<_>>()
            .join("\n");
        let plain = visible(&raw);
        if rx!(r"(?s)\*\*[^*]+\*\*").find_iter(&plain).count() > 1 {
            hit(out, "15", paragraph[0].0, &raw);
        }
        let mut lengths = Vec::new();
        for span in sentence_ranges(&plain) {
            let part = &plain[span.clone()];
            let start = span.start + part.len() - part.trim_start().len();
            let line = paragraph[0].0 + plain[..start].bytes().filter(|&b| b == b'\n').count();
            let excerpt = &raw[span.clone()];
            let len = words(part);
            let heading = part.trim_start().starts_with(['#', '|']);
            let procedure = !heading && (imperative(part) || numbered(part));
            lengths.push(len);
            if len > 25 && !heading {
                hit(out, "sentence-length", line, excerpt);
            }
            if procedure && rx!(r"(?i)\b(?:simply|easy|quickly)\b").is_match(part) {
                hit(out, "procedure-word", line, excerpt);
            }
            if matches!(p, Profile::Docs) {
                if procedure && len > 20 {
                    hit(out, "docs-instruction-length", line, excerpt);
                }
                if (procedure || rx!(r"(?i)\byou\s+will\s+(?:click|run|press|open|select|use|type|install|enter)\b").is_match(part))
                    && rx!(r"(?i)\bwill\b").is_match(part) {
                    hit(out, "docs-future", line, excerpt);
                }
                if rx!(r"(?i)\b(?:(?:proto|import|budget|check|script|build|test|file|store|config|cache|output|input|project|report|task|name|data|record|command|system|service|log)\s+){3}(?:proto|import|budget|check|script|build|test|file|store|config|cache|output|input|project|report|task|name|data|record|command|system|service|log)\b").is_match(part) {
                    hit(out, "docs-noun-chain", line, excerpt);
                }
            }
            if matches!(p, Profile::Epistemics) && rx!(r"(?i)\b(?:because|the reason is|was designed to|proves? that|certain(?:ly)?|shows? that)\b").is_match(part) {
                let inferred = rx!(r"(?i)\b(?:inferred|inference|my guess|i infer|i suspect|we infer|hypothesis)\b").is_match(part);
                let cited = links().is_match(excerpt) || urls().is_match(excerpt)
                    || rx!(r"\[(?:[0-9]+|evidence[- :][\w.-]+)\]|\b[\w./\\-]+\.[\w]+:[0-9]+\b").is_match(excerpt);
                if !inferred && !cited { hit(out, "epistemics-citation", line, excerpt); }
            }
        }
        if matches!(p, Profile::Docs)
            && lengths.len() >= 4
            && lengths
                .iter()
                .max()
                .zip(lengths.iter().min())
                .is_some_and(|(max, min)| max - min <= 3)
        {
            hit(out, "docs-monotone", paragraph[0].0, &raw);
        }
    }
}

pub(super) fn run(doc: &Markdown<'_>, p: &Profile, out: &mut Vec<Hit>) {
    if matches!(p, Profile::ZhTw) {
        for &(line, raw) in &doc.prose {
            let plain = visible(raw);
            if plain.contains(['—', '–', '―', '－', '─', '⸺', '⸻']) {
                hit(out, "zh-dash", line, raw);
            }
            let hedges = rx!(r"可能|或許|也許|大概|似乎|好像|恐怕|大約|應該|看來|不一定");
            if plain
                .split(['，', '、', '。', '；', '！', '？', ',', ';'])
                .any(|part| hedges.find_iter(part).count() >= 2)
            {
                hit(out, "zh-hedges", line, raw);
            }
        }
    } else {
        english_lines(doc, out);
        prose_sentences(doc, p, out);
    }
    if matches!(p, Profile::Owner) {
        for &(line, raw) in &doc.prose {
            let plain = visible(raw);
            for range in sentence_ranges(&plain) {
                let stmt = &raw[range.clone()];
                let visible_stmt = &plain[range];
                let action = imperative(visible_stmt) || rx!(r"(?i)\b(?:approve|reject|choose|review|confirm|decide)\s+(?:the|this|that|whether)\b").is_match(visible_stmt);
                let seen = unit_pattern().find_iter(stmt).any(|m| {
                    !stmt[..m.start()].ends_with('(')
                        || words(stmt[..m.start()].trim_matches(|c: char| !c.is_alphanumeric())) < 2
                });
                if !action {
                    if sha().find_iter(stmt).any(|m| is_sha(m.as_str())) {
                        hit(out, "owner-hash", line, raw);
                    }
                    if path_pattern()
                        .is_match(&mask(stmt, urls().find_iter(stmt).map(|m| m.range())))
                    {
                        hit(out, "owner-path", line, raw);
                    }
                    if seen {
                        hit(out, "owner-unit", line, raw);
                    }
                    if rx!(r"(?i)\b(?:accept-failed|not_implemented|waiting_on_owner|person_request|lease_lost|failed_accept|not_run|inconclusive_gate)\b").is_match(stmt) { hit(out, "owner-tag", line, raw); }
                }
            }
        }
    }
}
