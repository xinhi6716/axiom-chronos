const POTATO_MAP: &str = "engine/pstack-map/potato.toml";
const READINESS: &str = "docs/release-readiness-3.0.0.md";

impl Fixture {
    fn save_potato_index(&self, replacements: &str) {
        let rows = guard::parse_map(replacements).unwrap().entries;
        let mut source = String::new();
        for n in 1..=146 {
            let id = format!("PO-{n:02}");
            if !rows.iter().any(|row| row["id"] == id) {
                source.push_str(&format!(
                    "\n[[entry]]\nid = \"{id}\"\nowner = \"demo\"\ndisposition = \"reference\"\nreason = \"Fixture index\"\n"
                ));
            }
        }
        source.push_str(replacements);
        put(&self.repo, POTATO_MAP, &source);
        put(&self.repo, "engine/pstack-map/potato/continued.toml", "");
    }

    fn anchor(&mut self, rows: &[&str]) {
        let demo = &mut self.crosswalk.get_mut("skill:demo").unwrap().0;
        demo.extend(rows.iter().map(|row| row.to_string()));
        self.save_map();
    }

    fn save_deferrals(&self, lines: &str) {
        let path = self.repo.join(READINESS);
        let source = fs::read_to_string(&path).unwrap();
        let original = source.split("\n## Planned (3.1)\n").next().unwrap();
        put(
            &self.repo,
            READINESS,
            &format!("{original}\n## Planned (3.1)\n\n| Row | Owner | Release | Ruling |\n| --- | --- | --- | --- |\n{lines}\n"),
        );
    }
}

fn planned_pstack_row(id: &str, owner: &str) -> String {
    format!(
        r#"
[[entry]]
id = "{id}"
module = "{owner}"
state = "planned"
release = "3.1"
ruling = "PB-51"
code = ["src/future.rs::enforce"]
tests = [{{ fn = "tests/future.rs::enforces", first = "beta1-red" }}]
"#
    )
}

#[test]
fn fixture_release_rejects_deferral_rulings_as_deviations() {
    let mut fixture = Fixture::new();
    let row = FULL_DEVIATION_ROW;
    fixture.set_row_id(row);
    let evidence = fixture.evidence(&["windows"]);
    let _env = EvidenceEnv::set(&evidence);
    let reason = "Deliberate fixture difference";
    fixture.entry.state = "deviation".into();
    fixture.entry.code.clear();
    fixture.entry.tests.clear();
    let mut accepted = Vec::new();
    for ruling in ["R13", "PB-51", "PB-52"] {
        fixture.entry.deviation = Some((
            reason.into(),
            vec!["docs/fixture-evidence.md".into()],
            ruling.into(),
        ));
        fixture.save_map();
        put(
            &fixture.repo,
            READINESS,
            &format!("## Fail-first evidence\n\n## Pstack adoption\n\n| {row} | {reason} | {ruling} |\n"),
        );
        fixture.evidence(&[]);
        let findings = fixture.release();
        if ruling == "R13" {
            assert_clean(&findings, "a genuine deviation still passes F6");
        } else if !findings.iter().any(|message| {
            message.contains(row) && message.contains("deviation") && message.contains(ruling)
        }) {
            accepted.push(ruling);
        }
    }
    assert!(
        accepted.is_empty(),
        "deferral rulings cannot authorize a 3.0 deviation: {accepted:?}"
    );
}

#[test]
fn fixture_release_enforces_ruling_scope() {
    let mut fixture = Fixture::new();
    let baseline = fs::read_to_string(fixture.repo.join(READINESS)).unwrap();
    let evidence = fixture.evidence(&["windows"]);
    let _env = EvidenceEnv::set(&evidence);
    let reason = "Deliberate fixture difference";
    let mut accepted = Vec::new();
    for (id, state, ruling, approved) in [
        (ROW, "deviation", "R13", false),
        (PARTIAL_DEVIATION_ROW, "deviation", "R13", false),
        (FULL_DEVIATION_ROW, "mechanism", "R13", false),
        ("PM-01", "mechanism", "R13", false),
        ("SK-35", "deviation", "R14", false),
        (FULL_DEVIATION_ROW, "deviation", "R13", true),
        (PARTIAL_DEVIATION_ROW, "mechanism", "R13", true),
        ("PM-27", "mechanism", "R13", true),
    ] {
        fixture.set_row_id(id);
        fixture.entry = Entry {
            id: id.into(),
            state: state.into(),
            deviation: Some((reason.into(), vec!["docs/fixture-evidence.md".into()], ruling.into())),
            ..Entry::baseline()
        };
        let platforms: &[&str] = if state == "deviation" {
            fixture.entry.code.clear();
            fixture.entry.tests.clear();
            &[]
        } else {
            &["windows"]
        };
        fixture.save_map();
        put(&fixture.repo, READINESS, &format!("{baseline}\n| {id} | {reason} | {ruling} |\n"));
        fixture.evidence(platforms);
        let findings = fixture.release();
        if approved {
            assert_clean(&findings, id);
        } else if !findings
            .iter()
            .any(|finding| finding.contains(id) && finding.contains("deviation") && finding.contains(ruling))
        {
            accepted.push((id, state, ruling));
        }
    }
    assert!(
        accepted.is_empty(),
        "a deviation ruling must authorize the row and deviation kind: {accepted:?}"
    );
}

#[test]
fn fixture_release_requires_a_visible_four_column_deferral_table() {
    let mut fixture = Fixture::new();
    fixture.anchor(&["PL-034"]);
    put(&fixture.maps, "ab-run.toml", &planned_pstack_row("PL-034", "ab-run"));
    let row = "| PL-034 | ab-run | 3.1 | PB-51 |";
    let table = format!("| Row | Owner | Release | Ruling |\n| --- | --- | --- | --- |\n{row}\n");
    let evidence = fixture.evidence(&["windows"]);
    let _env = EvidenceEnv::set(&evidence);
    let baseline = fs::read_to_string(fixture.repo.join(READINESS)).unwrap();
    let mut accepted = Vec::new();
    for (case, body) in [
        ("fenced section", format!("\x60\x60\x60md\n## Planned (3.1)\n\n{table}\x60\x60\x60\n")),
        ("fenced table", format!("## Planned (3.1)\n\n   ~~~md\n{table}   ~~~\n")),
        ("indented code", format!("## Planned (3.1)\n\n    {row}\n")),
        ("commented table", format!("## Planned (3.1)\n\n<!--\n{table}-->\n")),
        ("raw HTML block", format!("## Planned (3.1)\n\n<div>\n{table}</div>\n")),
        ("hidden HTML container", format!("## Planned (3.1)\n\n<div hidden>\n\n{table}\n</div>\n")),
        ("nested hidden HTML", format!("## Planned (3.1)\n\n<DIV hidden>\n<div>example</div>\n\n{table}\n</DIV>\n")),
        ("hidden HTML heading", format!("<section hidden>\n\n## Planned (3.1)\n\n{table}\n</section>\n")),
        ("unsupported header", format!("## Planned (3.1)\n\n{}", table.replace("Owner", "Example"))),
        ("missing separator", format!("## Planned (3.1)\n\n| Row | Owner | Release | Ruling |\n{row}\n")),
        ("detached row", format!("## Planned (3.1)\n\n| Row | Owner | Release | Ruling |\n| --- | --- | --- | --- |\n\n{row}\n")),
    ] {
        put(&fixture.repo, READINESS, &format!("{baseline}\n{body}"));
        fixture.evidence(&["windows"]);
        if !fixture.release().iter().any(|message| {
            message.contains("PL-034") && message.contains("readiness")
        }) {
            accepted.push(case);
        }
    }
    assert!(
        accepted.is_empty(),
        "F6 requires a visible four-column deferral table: {accepted:?}"
    );
    put(&fixture.repo, READINESS, &format!("{baseline}\n  ##\tPlanned (3.1) ##\n\n<div hidden>\n\n{table}\n</div>\n\n{table}"));
    fixture.evidence(&["windows"]);
    assert_clean(&fixture.release(), "a visible table below a valid ATX heading");
}

#[test]
fn fixture_release_rejects_extra_rows_under_closed_atx_heading() {
    let fixture = Fixture::new();
    put(&fixture.maps, "ab-run.toml", &planned_pstack_row("PL-034", "ab-run"));
    fixture.save_deferrals(
        "| PL-034 | ab-run | 3.1 | PB-51 |\n\n## Planned (3.1) ##\n\n| Row | Owner | Release | Ruling |\n| --- | --- | --- | --- |\n| PM-42 | watch | 3.1 | PB-51 |",
    );
    let evidence = fixture.evidence(&["windows"]);
    let _env = EvidenceEnv::set(&evidence);
    finding(&fixture.release(), &["PM-42", "no approved planned entry"]);
}

#[test]
fn fixture_release_rejects_fenced_fail_first_evidence() {
    let fixture = Fixture::new();
    let baseline = fs::read_to_string(fixture.repo.join(READINESS)).unwrap();
    let readiness = baseline
        .replace("## Fail-first evidence\n", "## Fail-first evidence\n\n~~~md\n")
        .replace("## Pstack adoption", "~~~\n\n## Pstack adoption");
    put(&fixture.repo, READINESS, &readiness);
    let evidence = fixture.evidence(&["windows"]);
    let _env = EvidenceEnv::set(&evidence);
    finding(&fixture.release(), &[NAMED_TEST, "lacks named-assertion fail-first evidence"]);
}

#[test]
fn fixture_release_stops_deferrals_at_setext_heading() {
    let fixture = Fixture::new();
    put(&fixture.maps, "ab-run.toml", &planned_pstack_row("PL-034", "ab-run"));
    let baseline = fs::read_to_string(fixture.repo.join(READINESS)).unwrap();
    let body = "## Planned (3.1)\n\nExamples\n--------\n\n| Row | Owner | Release | Ruling |\n| --- | --- | --- | --- |\n| PL-034 | ab-run | 3.1 | PB-51 |\n";
    put(&fixture.repo, READINESS, &format!("{baseline}\n{body}"));
    let evidence = fixture.evidence(&["windows"]);
    let _env = EvidenceEnv::set(&evidence);
    finding(&fixture.release(), &["PL-034", "readiness"]);
}

#[test]
fn fixture_release_requires_readable_evidence_even_without_named_tests() {
    let mut fixture = Fixture::new();
    fixture.set_row_id(FULL_DEVIATION_ROW);
    fixture.entry.state = "deviation".into();
    fixture.entry.code.clear();
    fixture.entry.tests.clear();
    fixture.entry.deviation = Some((
        "Fixture deviation".into(),
        vec!["docs/fixture-evidence.md".into()],
        "R13".into(),
    ));
    fixture.save_map();
    put(
        &fixture.repo,
        READINESS,
        &format!("## Fail-first evidence\n\n## Pstack adoption\n\n{FULL_DEVIATION_ROW}: Fixture deviation (R13).\n"),
    );
    let evidence = fixture.evidence(&[]);
    let _env = EvidenceEnv::set(&evidence);
    assert_clean(&fixture.release(), "an empty evidence file suffices without any named test");
    fs::remove_file(&evidence).unwrap();
    finding(&fixture.release(), &["AXIOM_PSTACK_EVIDENCE"]);
    fs::create_dir(&evidence).unwrap();
    finding(&fixture.release(), &["AXIOM_PSTACK_EVIDENCE"]);
}

#[test]
fn fixture_release_accepts_only_authorized_pstack_deferrals() {
    let mut fixture = Fixture::new();
    fixture
        .crosswalk
        .get_mut("skill:demo")
        .unwrap()
        .0
        .push("PL-034".into());
    fixture.save_map();
    let planned = planned_pstack_row("PL-034", "ab-run");
    put(&fixture.maps, "ab-run.toml", &planned);
    fixture.save_deferrals("| `PL-034` | `ab-run` | 3.1 | PB-51 |");
    let evidence = fixture.evidence(&["windows", "linux"]);
    let _env = EvidenceEnv::set(&evidence);
    assert_clean(
        &fixture.release(),
        "approved Pstack deferral requires no evidence for its future test",
    );

    for replacement in [
        planned.replace("3.1", "3.0"),
        planned.replace("PB-51", "R14"),
        planned.replace("release = \"3.1\"", ""),
        planned.replace("PL-034", "PL-035"),
        planned.replace("ab-run", "evolve-loop"),
    ] {
        put(&fixture.maps, "ab-run.toml", &replacement);
        fixture.evidence(&["windows", "linux"]);
        finding(&fixture.release(), &["planned at release"]);
    }
    put(&fixture.maps, "ab-run.toml", &planned);
    for line in [
        "| PL-034-sibling | ab-run | 3.1 | PB-51 |",
        "| PL-034 | ab-run | 3.1 | PB-52 |",
        "| PL-034 | another-owner | 3.1 | PB-51 |",
        "| PL-034 | ab-run | 3.0 | PB-51 |",
        "| PL-034 | ab-run | 3.1 | PB-51 |\n| PL-034 | ab-run | 3.0 | PB-51 |",
    ] {
        fixture.save_deferrals(line);
        fixture.evidence(&["windows", "linux"]);
        finding(&fixture.release(), &["PL-034", "readiness"]);
    }

    let extra_records = [
        ("NOT-A-ROW", "| NOT-A-ROW | ab-run | 3.1 | PB-51 |"),
        ("GD-53", "| GD-53 | formal-template | 3.1 | PB-51 |"),
        ("XC-02", "XC-02 | demo | 3.1 | PB-51"),
        ("PO-56", "| PO-56 | demo | 3.1 | PB-51 |"),
        (
            "PM-42",
            "\n## Planned (3.1)\n\n| Row | Owner | Release | Ruling |\n| --- | --- | --- | --- |\n| PM-42 | watch | 3.1 | PB-51 |",
        ),
    ];
    let mut accepted = Vec::new();
    for (id, extra) in extra_records {
        fixture.save_deferrals(&format!("| PL-034 | ab-run | 3.1 | PB-51 |\n{extra}"));
        fixture.evidence(&["windows"]);
        if !fixture
            .release()
            .iter()
            .any(|message| message.contains(id) && message.contains("no approved planned entry"))
        {
            accepted.push(id);
        }
    }
    assert!(
        accepted.is_empty(),
        "F6 must reject readiness rows without an approved planned entry: {accepted:?}"
    );

    fixture.save_deferrals(
        "| PL-034 | ab-run | 3.1 | PB-51 |\n| PM-22 | ab-run | 3.1 | PB-51 |",
    );
    put(
        &fixture.maps,
        "ab-run.toml",
        &(planned + &planned_pstack_row("PM-22", "ab-run")),
    );
    fixture.evidence(&["windows", "linux"]);
    finding(&fixture.release(), &["PM-22", "planned at release"]);
}

#[test]
fn fixture_release_accepts_gd53_under_formal_template() {
    let mut fixture = Fixture::new();
    fixture.anchor(&["GD-53"]);
    let planned = planned_pstack_row("GD-53", "formal-template");
    put(&fixture.maps, "formal-template.toml", &planned);
    fixture.save_deferrals("| GD-53 | formal-template | 3.1 | PB-51 |");
    let evidence = fixture.evidence(&["windows"]);
    let _env = EvidenceEnv::set(&evidence);
    assert_clean(&fixture.release(), "GD-53 can be planned under formal-template");

    fs::remove_file(fixture.maps.join("formal-template.toml")).unwrap();
    put(
        &fixture.maps,
        "formal-verify.toml",
        &planned.replace("formal-template", "formal-verify"),
    );
    fixture.save_deferrals("| GD-53 | formal-verify | 3.1 | PB-51 |");
    fixture.evidence(&["windows"]);
    finding(&fixture.release(), &["GD-53", "planned at release"]);
}

#[test]
fn fixture_release_checks_potato_deferrals_and_index() {
    let fixture = Fixture::new();
    let row = r#"
[[entry]]
id = "PO-55"
owner = "workspace-split"
disposition = "adopt"
state = "planned"
release = "3.1"
ruling = "PB-51"
"#;
    fixture.save_potato_index(row);
    let evidence = fixture.evidence(&["windows", "linux"]);
    let _env = EvidenceEnv::set(&evidence);
    assert!(
        fixture
            .release()
            .iter()
            .any(|message| message.contains("PO-55") && message.contains("readiness")),
        "F6 must reject a Potato deferral missing its release-readiness row",
    );
    fixture.save_deferrals("| PO-55 | workspace-split | 3.1 | PB-51 |");
    fixture.evidence(&["windows", "linux"]);
    assert_clean(&fixture.release(), "approved Potato deferral");
    fixture.save_potato_index(&row.replace("PO-55", "PO-56"));
    fixture.save_deferrals("| PO-56 | workspace-split | 3.1 | PB-51 |");
    fixture.evidence(&["windows", "linux"]);
    finding(&fixture.release(), &["PO-56", "planned at release"]);

    fs::remove_file(fixture.repo.join(POTATO_MAP)).unwrap();
    fixture.evidence(&["windows", "linux"]);
    finding(&fixture.release(), &["potato.toml"]);
    put(&fixture.repo, POTATO_MAP, "[[entry]]\nid = ");
    fixture.evidence(&["windows", "linux"]);
    finding(&fixture.release(), &["potato.toml"]);
}

#[test]
fn fixture_release_uses_windows_evidence_for_3_0() {
    let fixture = Fixture::new();
    let evidence = fixture.evidence(&["windows"]);
    let _env = EvidenceEnv::set(&evidence);
    assert_clean(&fixture.release(), "3.0 F6 accepts Windows-only evidence");
    fixture.evidence(&["linux"]);
    finding(&fixture.release(), &["enforces_demo", "windows"]);
}

fn release_split_map(name: &str) -> guard::Mapping {
    let path = repo().join("engine/pstack-map").join(format!("{name}.toml"));
    fs::read_to_string(path)
        .ok()
        .and_then(|text| guard::parse_map(&text).ok())
        .unwrap_or_else(|| panic!("missing or invalid {name} map"))
}

#[test]
fn fixture_release_split_maps_record_approved_rows() {
    let expected: &[(&str, &[&str])] = &[
        (
            "evolve-loop",
            &[
                "SK-25", "SK-40", "SK-51", "GD-74", "GD-75", "GD-76", "GD-79", "PL-032",
                "PL-033", "PL-139", "PM-19",
                "PM-18", "PM-40",
            ],
        ),
        ("modes-live", &["AU-01", "AU-02", "AU-04", "AU-07", "GD-52", "SK-34"]),
        (
            "worktrees-fu",
            &["PL-037", "PL-062", "PL-069", "PL-154", "PL-159", "PL-164", "PR-24", "GD-55", "GD-56", "PL-119"],
        ),
        ("race-dispatch", &["SK-09", "GD-26", "PM-07"]),
        ("why-sources", &["SK-56", "SK-12", "SK-13", "SK-58"]),
        ("ab-run", &["PL-034"]),
        ("formal-template", &["SK-46", "GD-53"]),
        ("briefs-3-1", &[
            "GD-18", "GD-23", "GD-24", "GD-29", "GD-42", "GD-46", "GD-83", "PL-022",
            "PL-027", "PL-029", "PL-035", "PL-049", "PL-055", "PL-083", "PL-126", "PM-04",
            "PM-09", "PM-12", "PM-13", "PR-03", "PR-08", "PR-09", "PR-13", "PR-21",
            "SK-01", "SK-03", "SK-04", "SK-06", "SK-11", "SK-21", "SK-38", "SK-48",
            "SK-54",
            "PL-066", "PM-27", "SK-05",
        ]),
        ("council-3-1", &[
            "PM-08",
            "PR-06",
        ]),
        ("design-arms-3-1", &[
            "GD-25", "GD-28", "GD-85", "PL-099", "PL-100", "PL-166", "PR-05", "SK-02",
            "SK-07", "SK-08",
        ]),
        ("formal-verify-3-1", &[
            "GD-54", "SK-35",
        ]),
        ("playbook-router-3-1", &[
            "PL-157",
            "PL-138", "SK-43",
        ]),
        ("pstack-drift-guard-3-1", &[
            "GD-02", "PK-03",
        ]),
        ("pstack-gates-3-1", &[
            "AG-01", "GD-27", "GD-43", "GD-63", "PK-02", "PL-005", "PL-025", "PL-028",
            "PL-088", "PM-29", "SK-18", "SK-23", "SK-39", "SK-57",
        ]),
        ("registry-3-1", &[
            "PL-007", "PL-013", "PM-43",
            "PL-008", "PL-026", "SK-24",
        ]),
        ("release-3-1", &[
            "PL-018", "PL-070", "PL-073", "PL-098", "PL-120", "PM-11", "PM-16",
        ]),
        ("supervise-3-1", &[
            "PK-06", "PL-046", "PL-048", "PL-076", "PL-167", "PM-25", "PM-32",
            "GD-21", "PM-30",
        ]),
        ("verify-harness-3-1", &[
            "AU-03", "AU-05", "AU-06", "GD-50", "SK-33",
        ]),
        ("accept-gate-3-1", &[
            "GD-30", "GD-31", "GD-35", "GD-36", "PL-011", "PL-056", "PL-084", "SK-10",
        ]),
        ("core-session-3-1", &[
            "GD-22", "GD-73", "GD-82", "PL-110", "PM-24", "PR-12", "SK-26",
        ]),
        ("orch-core-3-1", &[
            "PM-03",
        ]),
        ("scheduler-3-1", &[
            "SK-14",
        ]),
    ];
    let maps = repo().join("engine/pstack-map");
    let mut fixture = Fixture::new();
    fixture.anchor(&expected.iter().flat_map(|(_, ids)| ids.iter().copied()).collect::<Vec<_>>());
    let mut readiness = String::new();
    let missing: Vec<_> = expected
        .iter()
        .filter(|(owner, _)| !maps.join(format!("{owner}.toml")).is_file())
        .map(|(owner, _)| *owner)
        .collect();
    assert!(
        missing.is_empty(),
        "approved Pstack deferrals need owner fragments: {missing:?}"
    );
    for (owner, ids) in expected {
        let map = release_split_map(owner);
        let actual: BTreeSet<_> = map
            .entries
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(actual, ids.iter().copied().collect(), "{owner} approved rows");
        for row in &map.entries {
            assert_eq!(row["module"], *owner);
            assert_eq!(row["state"], "planned");
            assert_eq!(row["release"], "3.1");
            let ruling = row["ruling"].as_str().unwrap();
            assert!(matches!(ruling, "PB-51" | "PB-52"));
            let id = row["id"].as_str().unwrap();
            readiness.push_str(&format!("| {id} | {owner} | 3.1 | {ruling} |\n"));
        }
        let path = format!("{owner}.toml");
        fs::copy(maps.join(&path), fixture.maps.join(path)).unwrap();
    }
    // Copy the real evidence referred to by deviations on the deferred rows.
    for path in [
        "src/orch/evidence/gates.rs",
        "tests/models_policy.rs",
        "tests/pstack_drift.rs",
        "tests/supervise.rs",
    ] {
        put(&fixture.repo, path, &fs::read_to_string(repo().join(path)).unwrap());
    }
    let crosswalk = "pstack-drift-guard.toml";
    let map = fs::read_to_string(fixture.maps.join(crosswalk)).unwrap();
    put(&fixture.maps, crosswalk, &map.replace(
        "rulings = [",
        r#"rulings = ["AM-2026-11-25-193", "#,
    ));
    assert_clean(&fixture.check(), "all 3.1 fragments pass normal map validation");
    let potato = release_split_map("potato");
    let expected_potato = [
        ("PO-09", "evolve-loop"),
        ("PO-12", "ab-run"),
        ("PO-46", "evolve-loop"),
        ("PO-47", "evolve-loop"),
        ("PO-55", "workspace-split"),
        ("PO-59", "comment-purge"),
        ("PO-80", "why-sources"),
        ("PO-102", "evolve-loop"),
        ("PO-103", "evolve-loop"),
        ("PO-111", "ab-run"),
        ("PO-139", "evolve-loop"),
        ("PO-146", "evolve-loop"),
        ("PO-104", "modes-live"),
        ("PO-02", "supervise-3-1"),
        ("PO-03", "briefs-3-1"),
        ("PO-06", "supervise-3-1"),
        ("PO-07", "pstack-gates-3-1"),
        ("PO-08", "modes-live"),
        ("PO-10", "capture-harness-3-1"),
        ("PO-11", "design-arms-3-1"),
        ("PO-112", "orch-core-3-1"),
        ("PO-116", "arch-live-3-1"),
        ("PO-118", "slop-lint-3-1"),
        ("PO-130", "council-followup-3-1"),
        ("PO-131", "arch-live-3-1"),
        ("PO-132", "slop-lint-3-1"),
        ("PO-135", "proof-receipts-3-1"),
        ("PO-136", "desk-gates-3-1"),
        ("PO-137", "pstack-skills-3-1"),
        ("PO-138", "verify-harness-3-1"),
        ("PO-140", "evolve-loop"),
        ("PO-141", "arch-live-3-1"),
        ("PO-19", "formal-verify-3-1"),
        ("PO-22", "pstack-gates-3-1"),
        ("PO-25", "pstack-gates-3-1"),
        ("PO-26", "proof-receipts-3-1"),
        ("PO-27", "proof-receipts-3-1"),
        ("PO-34", "supervise-3-1"),
        ("PO-35", "briefs-3-1"),
        ("PO-36", "slop-lint-3-1"),
        ("PO-39", "pstack-gates-3-1"),
        ("PO-40", "briefs-3-1"),
        ("PO-41", "briefs-3-1"),
        ("PO-42", "verify-harness-3-1"),
        ("PO-48", "core-session-3-1"),
        ("PO-60", "briefs-3-1"),
        ("PO-61", "pstack-gates-3-1"),
        ("PO-63", "briefs-3-1"),
        ("PO-64", "pstack-gates-3-1"),
        ("PO-65", "capture-harness-3-1"),
        ("PO-67", "watch-3-1"),
        ("PO-69", "capture-harness-3-1"),
        ("PO-72", "verify-harness-3-1"),
        ("PO-73", "formal-verify-3-1"),
        ("PO-74", "formal-verify-3-1"),
        ("PO-77", "council-3-1"),
        ("PO-81", "core-session-3-1"),
        ("PO-82", "briefs-3-1"),
        ("PO-83", "briefs-3-1"),
        ("PO-87", "orch-core-3-1"),
        ("PO-92", "playbook-router-3-1"),
        ("PO-93", "playbook-router-3-1"),
        ("PO-96", "pstack-skills-3-1"),
        ("PO-99", "core-session-3-1"),
        ("PO-113", "arch-3-1"),
        ("PO-114", "arch-3-1"),
        ("PO-115", "arch-3-1"),
        ("PO-123", "arch-3-1"),
        ("PO-125", "arch-3-1"),
        ("PO-126", "arch-3-1"),
        ("PO-127", "arch-3-1"),
        ("PO-17", "arch-3-1"),
        ("PO-57", "ab-run"),
    ];
    let mut potato_deferrals = String::new();
    for (id, owner) in expected_potato {
        let row = potato.entries.iter().find(|row| row["id"] == id).unwrap();
        assert_eq!(row["owner"], owner);
        assert_eq!(row["state"], "planned");
        assert_eq!(row["release"], "3.1");
        let ruling = row["ruling"].as_str().unwrap();
        assert!(matches!(ruling, "PB-51" | "PB-52"));
        if id == "PO-55" {
            assert_eq!(row["disposition"], "adopt");
        }
        if id == "PO-80" {
            assert_eq!(row["disposition"], "adapt");
        }
        readiness.push_str(&format!("| {id} | {owner} | 3.1 | {ruling} |\n"));
        potato_deferrals.push_str("\n[[entry]]\n");
        for (key, value) in row {
            potato_deferrals.push_str(&format!("{key} = {value}\n"));
        }
    }
    assert_eq!(
        potato
            .entries
            .iter()
            .filter(|row| row.get("release").and_then(serde_json::Value::as_str) == Some("3.1"))
            .count(),
        expected_potato.len(),
        "only approved Potato rows target 3.1"
    );
    fixture.save_potato_index(&potato_deferrals);
    fixture.save_deferrals(&readiness);
    let evidence = fixture.evidence(&["windows"]);
    let _env = EvidenceEnv::set(&evidence);
    assert_clean(&fixture.release(), "F6 recognizes every approved deferral");
}

#[test]
fn fixture_release_split_maps_have_one_pm22_and_pm42_owner() {
    let mut owners: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut plan_ports = Vec::new();
    for entry in fs::read_dir(repo().join("engine/pstack-map")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "toml") {
            continue;
        }
        let owner = path.file_stem().unwrap().to_str().unwrap();
        let map = release_split_map(owner);
        for row in map.entries {
            if matches!(row["id"].as_str(), Some("PM-22" | "PM-42")) {
                owners
                    .entry(row["id"].as_str().unwrap().into())
                    .or_default()
                    .push(owner.into());
            }
        }
        for port in map.ports {
            if port["upstream"] == "skills/poteto-mode/scripts/check-plan.test.ts" {
                plan_ports.push(port);
            }
        }
    }
    assert_eq!(
        owners,
        BTreeMap::from([
            ("PM-22".into(), vec!["registry".into()]),
            ("PM-42".into(), vec!["pstack-drift-guard".into()]),
        ]),
        "PM-22 and PM-42 each require one canonical row",
    );
    let registry = release_split_map("registry");
    let pm22 = registry.entries.iter().find(|row| row["id"] == "PM-22").unwrap();
    assert_eq!(pm22["module"], "registry");
    for reference in [
        "src/hook/policy.rs::shell_reason",
        "src/engine/approvals.rs::execute",
        "engine/registry/gates.json",
        "src/engine/mod.rs::OWN_FILES",
    ] {
        assert!(pm22["code"].as_array().unwrap().iter().any(|code| code == reference),
            "PM-22 must retain the {reference} mechanism");
    }
    for reference in [
        "tests/pstack_mechanisms.rs::dispatcher_force_push_denied_without_approval",
        "tests/gate_registry.rs::engine_installs_registry_assets_and_release_preapproval",
        "tests/gate_registry.rs::trusted_operator_resolution_permits_action_on_its_tree",
        "tests/approvals.rs::execution_checks_action_after_approval",
    ] {
        assert!(pm22["tests"].as_array().unwrap().iter().any(|test| test["fn"] == reference),
            "PM-22 must retain {reference} evidence");
    }
    assert!(
        plan_ports.is_empty(),
        "upstream deleted check-plan.test.ts in 0.15.43, so no Rust port may still claim it (AM-2026-11-25-193)"
    );
}
