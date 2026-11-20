use std::collections::BTreeSet;

use super::{style::words, text::*, Hit};

pub(super) struct Diagram<'a> {
    pub labels: Vec<(usize, &'a str)>,
    nodes: BTreeSet<&'a str>,
    connected: BTreeSet<&'a str>,
    edges: usize,
}

pub(super) fn is_mermaid(fence: &Fence<'_>) -> bool {
    fence.info.eq_ignore_ascii_case("mermaid")
}

pub(super) fn parse<'a>(fence: &Fence<'a>) -> Diagram<'a> {
    let mut diagram = Diagram {
        labels: Vec::new(),
        nodes: BTreeSet::new(),
        connected: BTreeSet::new(),
        edges: 0,
    };
    let token = rx!(r#"(?x)
        (?P<edge><(?:-+|=+|\.-+)>?|--+>|==+>|-\.+->|---+|===+|-\.+-)
        | (?P<pipe>\|[^|]*\|)
        | (?P<id>[A-Za-z_0-9][\w]*(?:-[\w]+)*)(?:\s*
          (?:\[+(?P<rect>[^\]\n]*)\]+|\(+(?P<round>[^)\n]*)\)+|\{+(?P<diamond>[^}\n]*)\}+)
        )?"#);
    for (i, &text) in fence.body.iter().enumerate() {
        let trim = text.trim();
        if trim.starts_with("%%") || trim.is_empty() || rx!(r"^(?:flowchart|graph|subgraph|direction|style|classDef|class|linkStyle|click|end)(?:\s|$)").is_match(trim) { continue; }
        for statement in trim.split(';') {
            let mut previous = None;
            let mut edge = false;
            for capture in token.captures_iter(statement) {
                if capture.name("edge").is_some() {
                    edge = true;
                } else if let Some(id) = capture.name("id") {
                    let id = id.as_str();
                    diagram.nodes.insert(id);
                    if let Some(from) = previous.filter(|_| edge) {
                        diagram.edges += 1;
                        diagram.connected.extend([from, id]);
                    }
                    for key in ["rect", "round", "diamond"] {
                        if let Some(label) = capture.name(key) {
                            diagram.labels.push((
                                fence.line + i + 1,
                                label.as_str().trim().trim_matches('"'),
                            ));
                        }
                    }
                    previous = Some(id);
                    edge = false;
                }
            }
        }
    }
    diagram
}

pub(super) fn run(doc: &Markdown<'_>, out: &mut Vec<Hit>) {
    let mut statements = BTreeSet::new();
    for paragraph in doc.paragraphs() {
        let prose = paragraph
            .iter()
            .map(|(_, line)| *line)
            .collect::<Vec<_>>()
            .join(" ");
        let plain = visible(&prose);
        statements.extend(
            sentence_ranges(&plain)
                .into_iter()
                .map(|range| normalized(&plain[range])),
        );
    }
    let mut labels_seen = BTreeSet::new();
    for fence in doc.fences.iter().filter(|fence| is_mermaid(fence)) {
        let diagram = parse(fence);
        let opening = doc.lines[fence.line - 1];
        if diagram.nodes.len() > 6 {
            hit(out, "visual-node-count", fence.line, opening);
        }
        if diagram.edges == 0 {
            hit(out, "visual-no-edges", fence.line, opening);
        } else if diagram.nodes != diagram.connected {
            hit(out, "visual-disconnected", fence.line, opening);
        }
        let mut here = BTreeSet::new();
        for (line, label) in diagram.labels {
            if words(label) > 8 {
                hit(out, "visual-label-length", line, label);
            }
            if rx!(r"^\s*[\w -]+[:：]\s*\S").is_match(label) {
                hit(out, "visual-tag", line, label);
            }
            let normalized = normalized(label);
            if !normalized.is_empty()
                && (statements.contains(&normalized)
                    || labels_seen.contains(&normalized)
                    || !here.insert(normalized.clone()))
            {
                hit(out, "visual-repeat", line, label);
            }
            here.insert(normalized);
        }
        labels_seen.extend(here);
    }
}
