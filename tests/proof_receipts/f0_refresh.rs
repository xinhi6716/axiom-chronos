use super::*;
#[test]
fn f0_manual_verify_updates_the_engine_output_digest() {
    let cycle = QualityCycle::run(Project::Python, "quality");
    cycle.verify();
    let repo = cycle._root.path().join("repo");
    let path = cycle.store.join("reports/one.verify.txt");
    let observation = cycle.store.join("reports/one.engine-verify.json");
    let original = fs::read(&path).unwrap();
    let before = fs::read(&observation).unwrap();
    fs::write(&path, "outdated output").unwrap();
    let mut stale: Value = serde_json::from_slice(&before).unwrap();
    stale["output_sha256"] = json!(axiom::seams::sha256_hex(b"outdated output"));
    fs::write(&observation, stale.to_string()).unwrap();
    let result = orch::record_verify(&cycle.store, "one", &repo).unwrap();
    assert_eq!(result.exit_code, 0, "{}", result.output);
    let observed: Value = serde_json::from_slice(&fs::read(&observation).unwrap()).unwrap();
    let output = fs::read(&path).unwrap();
    assert_eq!(observed["output_sha256"], axiom::seams::sha256_hex(&output));
    assert_ne!(output, b"outdated output");

    fs::remove_file(&observation).unwrap();
    fs::create_dir(&observation).unwrap();
    fs::write(&path, &original).unwrap();
    assert!(orch::record_verify(&cycle.store, "one", &repo).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::remove_dir(&observation).unwrap();
    fs::write(&observation, before).unwrap();
}

#[test]
fn f0_refresh_quality_on_an_existing_verify_tree() {
    let cycle = QualityCycle::run(Project::Python, "quality");
    let verify = cycle.verify();
    let mut receipt = cycle.receipt();
    receipt["e03_run"].as_array_mut().unwrap().retain(|r| r["kind"] == "verify");
    orch::proof::record(&cycle.store, "one", &receipt).unwrap();
    let repo = cycle._root.path().join("repo");
    let args = ["verify", "one", "--repo", repo.to_str().unwrap(), "--refresh-proof"].map(str::to_owned);
    let reports = cycle.store.join("reports");
    let output = fs::read(reports.join("one.verify.txt")).unwrap();
    let units = fs::read(cycle.store.join("units.tsv")).unwrap();
    let reply = orch::run(&cycle.store, &args, false, false);
    assert_eq!(reply.exit_code, 0, "{} {}", reply.stdout, reply.stderr);
    let receipt = cycle.receipt();
    for kind in ["types", "lint", "matrix"] {
        assert!(receipt["e03_run"].as_array().unwrap().iter()
            .any(|r| r["kind"] == kind && r["status"] == "PASS"), "{receipt}");
    }
    let before = cycle.rows.iter().filter(|r| r.kind == "verify").count();
    let after = orch::evidence(&cycle.store, "one").unwrap();
    assert_eq!(after.iter().filter(|r| r.kind == "verify").count(), before);
    assert_eq!(after.iter().rfind(|r| r.kind == "verify").unwrap(), verify);
    assert_eq!(fs::read(reports.join("one.verify.txt")).unwrap(), output);
    assert_eq!(fs::read(cycle.store.join("units.tsv")).unwrap(), units);

    fs::write(repo.join("broken.py"), "def broken(:\n").unwrap();
    let reply = orch::run(&cycle.store, &args, false, false);
    assert_ne!(reply.exit_code, 0, "{} {}", reply.stdout, reply.stderr);
    let receipt = cycle.receipt();
    assert!(receipt["e03_run"].as_array().unwrap().iter().any(|r|
        r["kind"] == "types" && r["status"] == "FAIL"), "{receipt}");
    assert!(receipt["e03_run"].as_array().unwrap().iter().any(|r|
        r["kind"] == "matrix" && r["status"] == "PASS"), "{receipt}");
}
