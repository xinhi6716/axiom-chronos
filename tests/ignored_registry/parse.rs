fn parse_registry(text: &str) -> Result<Vec<RegistryEntry>, Vec<String>> {
    struct RawEntry { line: usize, header: String, fields: BTreeMap<String, String> }
    let mut errors = Vec::new();
    let mut raw_entries: Vec<RawEntry> = Vec::new();
    let mut saw_version = false;

    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            if matches!(line, "[[ignore]]" | "[[group_skip]]") {
                raw_entries.push(RawEntry { line: line_no, header: line.to_owned(), fields: BTreeMap::new() });
            } else {
                errors.push(format!("{REGISTRY_PATH}:{line_no}: unsupported table header {line:?}"));
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            errors.push(format!("{REGISTRY_PATH}:{line_no}: expected key = value"));
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if raw_entries.is_empty() {
            if line == "version = 1" && !saw_version {
                saw_version = true;
            } else {
                errors.push(format!("{REGISTRY_PATH}:{line_no}: unexpected header key {key:?} = {value:?}"));
            }
            continue;
        }
        let Some(parsed) = toml_string(value) else {
            errors.push(format!("{REGISTRY_PATH}:{line_no}: invalid string value for {key:?}"));
            continue;
        };
        let current = raw_entries.last_mut().expect("entry exists");
        if current.fields.insert(key.to_owned(), parsed).is_some() {
            errors.push(format!("{REGISTRY_PATH}:{line_no}: duplicate key {key:?} in entry starting at line {}", current.line));
        }
    }

    if !saw_version {
        errors.push(format!("{REGISTRY_PATH}: missing version = 1 header"));
    }
    let mut entries = Vec::with_capacity(raw_entries.len());
    let mut seen = BTreeSet::new();
    let module_set: BTreeSet<&str> = MODULE_IDS.iter().copied().collect();

    for raw in raw_entries {
        let is_group_skip = raw.header == "[[group_skip]]";
        let raw_resolution = raw.fields.get("resolution").map(String::as_str);
        let allowed: &[&str] = if is_group_skip {
            &["file", "group", "test", "reason", "owner", "resolution", "runner"]
        } else {
            &["file", "test", "reason", "owner", "resolution", "runner"]
        };
        for key in raw.fields.keys() {
            let deferral_field = raw_resolution == Some("deferred_3_1")
                && matches!(key.as_str(), "ruling" | "readiness");
            if !allowed.contains(&key.as_str()) && !deferral_field {
                errors.push(format!("{REGISTRY_PATH}:{}: unknown key {key:?}", raw.line));
            }
        }
        let file = raw.fields.get("file").cloned().unwrap_or_default();
        if !valid_repo_rs_path(&file) {
            errors.push(format!("{REGISTRY_PATH}:{}: invalid file path {file:?}", raw.line));
        }
        let test = raw.fields.get("test").cloned().unwrap_or_default();
        if test.is_empty() || test.trim() != test || test.chars().any(char::is_whitespace) {
            errors.push(format!("{REGISTRY_PATH}:{}: invalid test name {test:?}", raw.line));
        }
        let reason = raw.fields.get("reason").cloned().unwrap_or_default();
        if reason.trim().is_empty() {
            errors.push(format!("{REGISTRY_PATH}:{}: missing reason", raw.line));
        } else if contains_beta1(&reason) {
            errors.push(format!("{REGISTRY_PATH}:{}: reason must not contain {BETA1_MARKER}: {reason:?}", raw.line));
        }
        let owner = raw.fields.get("owner").cloned().unwrap_or_default();
        if raw_resolution != Some("deferred_3_1") && !module_set.contains(owner.as_str()) {
            errors.push(format!("{REGISTRY_PATH}:{}: unknown owner module {owner:?}", raw.line));
        }
        let runner = raw.fields.get("runner").cloned();
        let resolution = match raw_resolution {
            Some("remove") => {
                if runner.is_some() {
                    errors.push(format!("{REGISTRY_PATH}:{}: remove entry must not specify runner", raw.line));
                }
                Resolution::Remove
            }
            Some("manual_runner") => match runner {
                Some(value) if !value.trim().is_empty() => {
                    if contains_beta1(&value) {
                        errors.push(format!("{REGISTRY_PATH}:{}: runner must not contain {BETA1_MARKER}: {value:?}", raw.line));
                    }
                    Resolution::ManualRunner { runner: value }
                }
                _ => {
                    errors.push(format!("{REGISTRY_PATH}:{}: manual_runner requires non-empty runner", raw.line));
                    Resolution::ManualRunner { runner: String::new() }
                }
            },
            Some("deferred_3_1") => match ignore_deferral::readiness_note(&raw.fields) {
                Ok(note) => Resolution::Deferred31 { readiness: note.to_owned() },
                Err(detail) => {
                    errors.push(format!("{REGISTRY_PATH}:{}: {detail}", raw.line));
                    continue;
                }
            },
            other => {
                errors.push(format!("{REGISTRY_PATH}:{}: invalid resolution {other:?}", raw.line));
                Resolution::Remove
            }
        };
        let kind = if is_group_skip {
            let group = raw.fields.get("group").cloned().unwrap_or_default();
            if group.trim().is_empty() {
                errors.push(format!("{REGISTRY_PATH}:{}: group_skip requires non-empty group", raw.line));
            } else if file != DESKTOP_ARCH_PATH {
                errors.push(format!("{REGISTRY_PATH}:{}: group_skip file must be {DESKTOP_ARCH_PATH}, got {file:?}", raw.line));
            } else if test != format!("{group}::violations") {
                errors.push(format!("{REGISTRY_PATH}:{}: group_skip test {test:?} must equal {group}::violations", raw.line));
            }
            EntryKind::GroupSkip { group }
        } else {
            EntryKind::Ignore
        };
        if !file.is_empty() && !test.is_empty() && !seen.insert((file.clone(), test.clone())) {
            errors.push(format!("{REGISTRY_PATH}:{}: duplicate registry entry for {file}::{test}", raw.line));
        }
        entries.push(RegistryEntry { line: raw.line, kind, file, test, reason, owner, resolution });
    }
    if errors.is_empty() { Ok(entries) } else { Err(errors) }
}
