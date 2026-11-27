use super::*;
fn funnel_nodes(f: &funnel::Funnel) -> Vec<dto::FunnelNode> {
    let mut nodes = vec![];
    for (key, label, count) in [
        ("total", "Total", f.total),
        ("deduplicated", "Deduplicated", f.deduplicated),
        ("duplicates", "Duplicates", f.duplicates),
        ("screened_in", "Screened in", f.screened_in),
        ("screened_out", "Screened out", f.screened_out),
        ("pending", "Pending", f.pending),
        ("unprocessed", "Unprocessed", f.unprocessed),
        ("read", "Read", f.read),
        ("read_failed", "Read failed", f.read_failed),
    ] {
        nodes.push(dto::FunnelNode {
            key: key.into(),
            label: label.into(),
            count,
        });
    }
    for (reason, count) in &f.out_reasons {
        nodes.push(dto::FunnelNode {
            key: format!(
                "screened_out:{}",
                if reason == "(none)" { "" } else { reason }
            ),
            label: reason.clone(),
            count: *count,
        });
    }
    for (reason, count) in &f.fail_reasons {
        nodes.push(dto::FunnelNode {
            key: format!(
                "read_failed:{}",
                if reason == "(none)" { "" } else { reason }
            ),
            label: reason.clone(),
            count: *count,
        });
    }
    nodes
}
pub(super) fn map_display(ix: &Index) -> Res<dto::MapDisplay> {
    let map = stages::research_map(ix, crate::seams::Clock::now_ms(&crate::seams::SystemClock));
    let (funnel, mut notices) = match funnel::funnel(ix) {
        Ok(funnel) => (funnel_nodes(&funnel), vec![]),
        Err(error) => (
            vec![],
            vec![dto::ResearchNotice {
                kind: error.kind,
                message: error.message,
            }],
        ),
    };
    if let Some(store) = &ix.located().store {
        let path = store.join("units.tsv");
        if let Err(error) = std::fs::read_to_string(&path) {
            notices.push(dto::ResearchNotice {
                kind: "store_unavailable".into(),
                message: format!("{}: {error}", path.display()),
            });
        }
    }
    use crate::desktop::i18n::Lang;
    let en = map_format::map_lines(&map, Lang::En);
    let zh = map_format::map_lines(&map, Lang::ZhTw);
    let current = map
        .stages
        .iter()
        .position(|s| !matches!(s.state, stages::StageState::Done));
    let render = |line: &map_format::MapLine| {
        let mut text = format!("{} — {}", line.label, line.state_text);
        if let Some(progress) = &line.progress_text {
            text.push_str(&format!(" · {progress}"));
        }
        text.push_str(&format!(" · {}", line.gate_text));
        for stale in &line.stale_text {
            text.push_str(&format!(" · {stale}"));
        }
        text
    };
    Ok(dto::MapDisplay {
        title: ix.located().manifest.title.clone(),
        status: map_format::blocker_text(&map, Lang::En).unwrap_or_else(|| map_format::status_text(&map.status, Lang::En)),
        status_zh: map_format::blocker_text(&map, Lang::ZhTw).unwrap_or_else(|| map_format::status_text(&map.status, Lang::ZhTw)),
        engineering_en: map
            .engineering
            .as_ref()
            .map(|e| map_format::engineering_text(e, Lang::En)),
        engineering_zh: map
            .engineering
            .as_ref()
            .map(|e| map_format::engineering_text(e, Lang::ZhTw)),
        repro_en: map
            .repro
            .as_ref()
            .map(|r| map_format::repro_text(r, Lang::En)),
        repro_zh: map
            .repro
            .as_ref()
            .map(|r| map_format::repro_text(r, Lang::ZhTw)),
        stale_en: map
            .stale
            .iter()
            .map(|s| map_format::stale_text(s, Lang::En))
            .collect(),
        stale_zh: map
            .stale
            .iter()
            .map(|s| map_format::stale_text(s, Lang::ZhTw))
            .collect(),
        stages: map
            .stages
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let output = ix
                    .located()
                    .manifest
                    .stages
                    .iter()
                    .find(|stage| stage.id == s.id)
                    .and_then(|stage| stage.outputs.first())
                    .map(|id| match ix.located().artifact(id).map(|a| &a.role) {
                        Some(
                            engine::manifest::Role::Measurements
                            | engine::manifest::Role::RawMeasurements,
                        ) => dto::Tab::Dataset,
                        Some(engine::manifest::Role::Evidence) => dto::Tab::Evidence,
                        _ => dto::Tab::Sources,
                    });
                dto::MapStage {
                    id: s.id.clone(),
                    label: s.label.clone(),
                    state: format!("{:?}", s.state),
                    gate: format!("{:?}", s.gate),
                    progress: en[i].progress_text.clone(),
                    stale: en[i].stale_text.clone(),
                    text_en: render(&en[i]),
                    text_zh: render(&zh[i]),
                    tone: format!("{:?}", en[i].tone),
                    current: current == Some(i),
                    output,
                }
            })
            .collect(),
        funnel,
        notices,
    })
}
pub(super) fn sources_display(ix: &Index, view: &dto::TabView) -> Res<dto::SourcesDisplay> {
    let funnel = funnel::funnel(ix)?;
    let node = view
        .node
        .as_deref()
        .and_then(Node::from_key)
        .unwrap_or(Node::Total);
    let (rows, total) = funnel::rows(ix, &node, view.offset, 200)?;
    Ok(dto::SourcesDisplay {
        nodes: funnel_nodes(&funnel),
        rows: rows
            .into_iter()
            .map(|r| dto::SourceRow {
                id: r.record_id,
                path: r.path,
                sha256: r.sha256,
                title: r.title,
                doi: r.doi,
                group: r.duplicate_group,
                decision: match r.decision {
                    funnel::Decision::Included => "Included".into(),
                    funnel::Decision::Excluded { reason } => format!("Excluded: {reason}"),
                    funnel::Decision::Pending { reason } => format!("Pending: {reason}"),
                    funnel::Decision::Failed { reason } => format!("Failed: {reason}"),
                    funnel::Decision::Duplicate { of_group } => format!("Duplicate: {of_group}"),
                    funnel::Decision::Unprocessed => "Unprocessed".into(),
                },
                page: None,
                locate_state: "not selected".into(),
            })
            .collect(),
        total,
        offset: view.offset,
        sample: match view
            .selection
            .as_deref()
            .and_then(|s| s.strip_prefix("sample:"))
            .and_then(|s| s.parse().ok())
        {
            Some(seed) => funnel::sample(ix, &node, 5, seed)?,
            None => vec![],
        },
        notices: vec![],
    })
}
pub(crate) fn evidence_display(
    ix: &Index,
    view: &dto::TabView,
    selected_entity: Option<&str>,
) -> Res<dto::EvidenceDisplay> {
    let layer = if view.node.as_deref() == Some("raw") {
        evidence::Layer::Raw
    } else {
        evidence::Layer::Literature
    };
    let (entities, total) = evidence::entities(ix, layer.clone(), view.offset, 20)?;
    let mut items = Vec::new();
    let mut notices = Vec::new();
    let mut conditions = Vec::new();
    let mut contradictions = Vec::new();
    if let Some(entity) = selected_entity
        .filter(|selected| entities.iter().any(|name| name == selected))
        .map(str::to_owned)
        .or_else(|| entities.first().cloned())
        .as_ref()
    {
        let group = evidence::group(ix, entity, layer)?;
        conditions = group
            .conditions
            .iter()
            .map(|condition| dto::EvidenceCondition {
                id: condition.condition_id.clone(),
                rows: condition
                    .rows
                    .iter()
                    .map(|row| dto::EvidenceRow {
                        text: format!(
                            "{}: {} {}",
                            row.variable, row.value_original, row.unit_original
                        ),
                        evidence: row.evidence.clone(),
                    })
                    .collect(),
            })
            .collect();
        contradictions = group
            .contradictions
            .iter()
            .map(|c| dto::EvidenceContradiction {
                text: format!("{} · {}", c.condition_id, c.variable),
                a: format!("{} {}", c.a.value_original, c.a.unit_original),
                b: format!("{} {}", c.b.value_original, c.b.unit_original),
            })
            .collect();
        let ids: std::collections::BTreeSet<_> = group
            .conditions
            .into_iter()
            .flat_map(|condition| condition.rows)
            .flat_map(|row| row.evidence)
            .collect();
        for id in ids {
            match evidence::item(ix, &id) {
                Ok(item) => items.push(dto::EvidenceItem {
                    id: item.evidence_id,
                    record_id: item.record_id,
                    layer: format!("{:?}", item.layer),
                    quote: item.quote,
                    locator: format!("{:?}", item.locator),
                    target: None,
                    image: None,
                    notice: None,
                }),
                Err(error) => notices.push(dto::ResearchNotice {
                    kind: error.kind,
                    message: error.message,
                }),
            }
        }
    }
    Ok(dto::EvidenceDisplay {
        layers: vec!["literature".into(), "raw".into()],
        entities,
        conditions,
        contradictions,
        pdf_available: ix.located().has(engine::manifest::Capability::PdfPages),
        items,
        total,
        offset: view.offset,
        notices,
    })
}
pub(crate) fn dataset_display(ix: &Index, view: &dto::TabView) -> Res<dto::DatasetDisplay> {
    let layer = if view.node.as_deref() == Some("raw") {
        DataLayer::Raw
    } else {
        DataLayer::Extracted
    };
    let engine_view = engine_view(view);
    let (page, validation, missing) =
        dataset::load_page(ix, layer, &engine_view.filters, view.offset)?;
    let names = [
        "paper_or_source",
        "condition_id",
        "variable",
        "entity",
        "original",
        "unit_original",
        "canonical",
        "unit_canonical",
        "conversion",
        "quality_grade",
    ];
    let rows = page
        .rows
        .into_iter()
        .map(|r| dto::DatasetRow {
            text_en: dataset::row_text(&r, crate::desktop::i18n::Lang::En),
            text_zh: dataset::row_text(&r, crate::desktop::i18n::Lang::ZhTw),
            layer: if r.layer == DataLayer::Raw {
                "raw"
            } else {
                "extracted"
            }
            .into(),
            id: r.record_id,
            cells: vec![
                r.paper_or_source,
                r.condition_id,
                r.variable,
                r.entity,
                format!("{:?}", r.original),
                r.unit_original,
                format!("{:?}", r.canonical),
                r.unit_canonical,
                format!("{:?}", r.conversion),
                r.quality_grade.unwrap_or_default(),
            ],
            evidence: r.evidence,
            flags: r.flags,
        })
        .collect();
    Ok(dto::DatasetDisplay {
        validation_en: dataset::validation_text(&validation, crate::desktop::i18n::Lang::En),
        validation_zh: dataset::validation_text(&validation, crate::desktop::i18n::Lang::ZhTw),
        missing: missing
            .iter()
            .map(|m| format!("{} {}/{}", m.column, m.missing, m.total))
            .collect(),
        columns: names
            .iter()
            .map(|n| dto::DatasetColumn {
                key: (*n).into(),
                label: (*n).into(),
            })
            .collect(),
        rows,
        total: page.total,
        offset: page.offset,
        preview: false,
        filters: view.filters.clone(),
        notices: vec![dto::ResearchNotice {
            kind: "validation".into(),
            message: format!("{:?}", validation),
        }],
    })
}

pub(super) fn preview_display(rows: Vec<engine::read::Row>) -> dto::DatasetDisplay {
    let columns: Vec<_> = rows
        .iter()
        .flat_map(|row| row.fields.keys().cloned())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    dto::DatasetDisplay {
        columns: columns
            .iter()
            .map(|key| dto::DatasetColumn {
                key: key.clone(),
                label: key.clone(),
            })
            .collect(),
        total: rows.len(),
        preview: true,
        rows: rows
            .into_iter()
            .map(|row| dto::DatasetRow {
                id: row.number.to_string(),
                cells: columns
                    .iter()
                    .map(|key| row.fields.get(key).cloned().unwrap_or_default())
                    .collect(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}
