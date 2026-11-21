use super::*;

fn lineage(store: &Path, unit: &str) -> Res<BTreeSet<String>> {
    let mut units = BTreeSet::new();
    let mut next = Some(unit.to_owned());
    while let Some(id) = next {
        base::require_slug("matrix unit", &id)?;
        if !units.insert(id.clone()) {
            return Err(Failure::new("red_invalid", "cyclic fix ancestry in matrix history"));
        }
        next = crate::orch::store::fixed_unit(store, &id)?;
    }
    Ok(units)
}

fn matches(proof: &RowProof, row: &TestRow, digest: &str) -> bool {
    proof.kind.unwrap_or(RowKind::New).needs_red() && proof.source.is_none()
        && proof.obligation == obligation(row) && proof.file_sha256 == digest
}

fn read_source(store: &Path, current: &Checkpoint, row: &TestRow, digest: &str, source: &Origin)
    -> Res<(Checkpoint, String)> {
    base::require_slug("matrix attempt", &source.attempt)?;
    if source.row.is_empty() || !source.row.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') {
        return Err(row_error("red_invalid", row, "has an invalid source row id"));
    }
    let invalid = || row_error("red_invalid", row, "has no matching earlier original-base RED");
    let bytes = fs::read(archive(store, &source.unit, &source.attempt)).map_err(|_| invalid())?;
    let prior: Checkpoint = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if prior.unit != source.unit || prior.attempt_id != source.attempt || prior.original_commit.is_none()
        || (prior.unit == current.unit && prior.attempt_id == current.attempt_id) {
        return Err(invalid());
    }
    let proof = prior.red_rows.get(&source.row).filter(|p| matches(p, row, digest)).ok_or_else(invalid)?;
    let rows = evidence(store, &prior.unit)?;
    let end = if prior.unit == current.unit { current.evidence_start } else { rows.len() };
    let command = format!("{}|{}|{}", prior.attempt_id, source.row, row.command);
    if !rows.get(prior.evidence_start..end).unwrap_or(&[]).iter().any(|r|
        r.kind == "red" && r.command == command && r.exit_code == proof.exit_code && r.commit == proof.tree) {
        return Err(invalid());
    }
    let filename = format!("{}.{}.red.{}.txt", prior.unit, prior.attempt_id, source.row);
    let output = fs::read_to_string(store.join("reports").join(filename)).map_err(|_| invalid())?;
    if proof.output_sha256 != sha256_hex(output.as_bytes()) || !named_failure(&output, proof.exit_code, row) {
        return Err(row_error("red_tampered", row, "earlier RED transcript changed"));
    }
    Ok((prior, output))
}

pub(super) fn check_origin(store: &Path, current: &Checkpoint, row: &TestRow, digest: &str, source: &Origin) -> Res<()> {
    if !lineage(store, &current.unit)?.contains(&source.unit) {
        return Err(row_error("red_invalid", row, "source belongs to another unit"));
    }
    read_source(store, current, row, digest, source).map(|_| ())
}

pub(super) fn find(store: &Path, cp: &Checkpoint, row: &TestRow, digest: &str) -> Res<(Checkpoint, Origin, String)> {
    let units = lineage(store, &cp.unit)?;
    let dir = store.join("reports");
    let files = match fs::read_dir(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound =>
            return Err(row_error("red_invalid", row, "has no earlier RED")),
        result => result.map_err(|e| Failure::new("io", e.to_string()))?,
    };
    for file in files {
        let file = file.map_err(|e| Failure::new("io", e.to_string()))?;
        let name = file.file_name();
        let Some((unit, attempt)) = name.to_str().and_then(|s| s.strip_suffix(".red.json")).and_then(|s| s.split_once('.')) else { continue };
        if !units.contains(unit) || (unit == cp.unit && attempt == cp.attempt_id) { continue; }
        let bytes = fs::read(file.path()).map_err(|e| Failure::new("io", e.to_string()))?;
        let prior: Checkpoint = serde_json::from_slice(&bytes).map_err(|_| row_error("red_invalid", row, "has an unreadable earlier receipt"))?;
        let Some((id, _)) = prior.red_rows.iter().find(|(_, p)| matches(p, row, digest)) else { continue };
        let source = Origin { unit: unit.into(), attempt: attempt.into(), row: id.clone() };
        let (prior, output) = read_source(store, cp, row, digest, &source)?;
        return Ok((prior, source, output));
    }
    Err(row_error("red_invalid", row, "has no earlier RED for the same obligation and test bytes"))
}
