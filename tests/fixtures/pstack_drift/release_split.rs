const POTATO_MAP: &str = "engine/pstack-map/potato.toml";
const READINESS: &str = "docs/release-readiness-3.0.0.md";

impl Fixture {
    fn save_potato_index(&self, replacements: &str) {
        let replacements = guard::parse_map(replacements).unwrap();
        let mut source = String::new();
        for n in 1..=146 {
            let id = format!("PO-{n:02}");
            if !replacements.entries.iter().any(|row| row["id"] == id) {
                source.push_str(&format!(
                    "\n[[entry]]\nid = \"{id}\"\nowner = \"demo\"\ndisposition = \"reference\"\nreason = \"Fixture index\"\n"
                ));
            }
        }
        for row in &replacements.entries {
            source.push_str("\n[[entry]]\n");
            for (key, value) in row {
                source.push_str(&format!("{key} = {value}\n"));
            }
        }
        put(&self.repo, POTATO_MAP, &source);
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
fn fixture_release_accepts_only_authorized_pstack_deferrals() {
    let mut fixture = Fixture::new();
    fixture
        .crosswalk
        .get_mut("skill:demo")
        .unwrap()
        .0
        .push("PL-034".into());
    fixture.save_map();
    let main_path = fixture.maps.join("pstack-drift-guard.toml");
    let main = fs::read_to_string(&main_path).unwrap();
    fs::write(
        &main_path,
        main.replace("\"R14\"", "\"R14\", \"PB-51\", \"PB-52\""),
    )
    .unwrap();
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

    fixture.save_deferrals("| PL-034 | ab-run | 3.1 | PB-51 |\n| PM-22 | ab-run | 3.1 | PB-51 |");
    put(
        &fixture.maps,
        "ab-run.toml",
        &(planned + &planned_pstack_row("PM-22", "ab-run")),
    );
    fixture.evidence(&["windows", "linux"]);
    finding(&fixture.release(), &["PM-22", "planned at release"]);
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
        fixture.release().iter().any(|message| message.contains("PO-55") && message.contains("readiness")),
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
        ("evolve-loop", &["SK-25", "SK-40", "SK-51", "GD-74", "GD-75", "GD-76", "GD-79", "PL-032", "PL-033", "PL-139", "PM-19"]),
        ("modes-live", &["AU-01", "AU-02", "AU-04", "AU-07"]),
        ("worktrees-fu", &["PL-037", "PL-062", "PL-069", "PL-154", "PL-159", "PL-164", "PR-24", "GD-55"]),
        ("race-dispatch", &["SK-09", "GD-26"]),
        ("why-sources", &["SK-56"]),
        ("ab-run", &["PL-034"]),
        ("formal-template", &["SK-46"]),
    ];
    let maps = repo().join("engine/pstack-map");
    let missing: Vec<_> = expected
        .iter()
        .filter(|(owner, _)| !maps.join(format!("{owner}.toml")).is_file())
        .map(|(owner, _)| *owner)
        .collect();
    assert!(missing.is_empty(), "approved Pstack deferrals need owner fragments: {missing:?}");
    for (owner, ids) in expected {
        let map = release_split_map(owner);
        let actual: BTreeSet<_> = map.entries.iter().map(|row| row["id"].as_str().unwrap()).collect();
        assert_eq!(actual, ids.iter().copied().collect(), "{owner} approved rows");
        for row in &map.entries {
            assert_eq!(row["module"], *owner);
            assert_eq!(row["state"], "planned");
            assert_eq!(row["release"], "3.1");
            assert!(matches!(row["ruling"].as_str(), Some("PB-51" | "PB-52")));
        }
    }
    let potato = release_split_map("potato");
    for (id, owner, disposition) in [
        ("PO-55", "workspace-split", "adopt"),
        ("PO-80", "why-sources", "adapt"),
    ] {
        let row = potato.entries.iter().find(|row| row["id"] == id).unwrap();
        assert_eq!(row["disposition"], disposition);
        assert_eq!(row["owner"], owner);
        assert_eq!(row["state"], "planned");
        assert_eq!(row["release"], "3.1");
    }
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
                owners.entry(row["id"].as_str().unwrap().into()).or_default().push(owner.into());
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
            ("PM-22".into(), vec!["prompts".into()]),
            ("PM-42".into(), vec!["pstack-drift-guard".into()]),
        ]),
        "PM-22 and PM-42 each require one canonical row",
    );
    assert_eq!(plan_ports.len(), 1, "check-plan requires one Rust port");
    assert_eq!(plan_ports[0]["port"], "tests/brief_gate.rs::pstack_check_plan");
}
