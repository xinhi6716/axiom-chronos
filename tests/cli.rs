#[path = "cli/command_cases.rs"]
mod command_cases;
mod common;
#[path = "cli/doctor_cases.rs"]
mod doctor_cases;

const DESTRUCTIVE_ORCH: &[&[&str]] = &[
    &["unit", "set", "a", "--state", "pending"], &["unit", "supersede", "a", "--by", "b"],
    &["inbox", "drain"], &["release", "a", "--attempt", "one"], &["gate", "resolve", "g", "--answer", "yes"],
    &["waive", "a", "1", "--reason", "fixture"], &["map", "amend", "m", "--text", "amendment"],
    &["schedule", "release", "m", "--reason", "fixture"],
    &["unit", "add", "b", "--track", "m", "--fixes", "a", "--brief", "brief"],
];

fn preview_cases() -> (bool, bool) {
    use std::{fs, net::TcpListener, path::Path, process::Command};
    fn tree(root: &Path) -> Vec<(std::path::PathBuf, String)> {
        fn walk(root:&Path, dir:&Path, out:&mut Vec<(std::path::PathBuf,String)>) {
            for e in fs::read_dir(dir).unwrap() {
                let p=e.unwrap().path();
                out.push((p.strip_prefix(root).unwrap().into(), if p.is_dir(){"directory".into()}else{axiom::seams::sha256_hex(&fs::read(&p).unwrap())}));
                if p.is_dir(){walk(root,&p,out)}
            }
        }
        let mut result=vec![]; walk(root,root,&mut result); result.sort(); result
    }
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let store = home.join("orchestrate/demo");
    let repo = home.join("repo");
    fs::create_dir_all(store.join("inbox")).unwrap(); fs::create_dir(&repo).unwrap();
    fs::write(store.join("units.tsv"),"id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tm\tfailed\t\t\t\t\nb\tm\tpending\t\t\t\t\n").unwrap();
    fs::write(store.join("inbox/a.tsv"),"fixture").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap(); listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap().to_string(); let remote = format!("http://{address}");
    for args in [vec!["init", "-q"], vec!["remote", "add", "origin", remote.as_str()]] {assert!(Command::new("git").current_dir(&repo).args(args).status().unwrap().success());}
    let before = tree(home);
    let sandbox_home = tempfile::tempdir().unwrap();
    let executable = std::path::PathBuf::from(env!("CARGO_BIN_EXE_axiom"));
    let mut unchanged=true;
    let mut offline=true;
    let sandbox = axiom::sandbox::available();
    for args in DESTRUCTIVE_ORCH {
        for isolate in [false,true] {
            if isolate && sandbox.is_err() {continue;}
            let mut cli=Command::new(&executable);
            cli.current_dir(&repo).env("AXIOM_HOME",home).env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA").env("ORCH_STORE",&store)
                .env("HTTP_PROXY",&remote).env("HTTPS_PROXY",&remote).env("ALL_PROXY",&remote).env("GH_HOST",&address)
                .args(["orch","--json"]).args(*args).arg("--dry-run");
            let (status, stdout, stderr) = if isolate {
                use std::io::Read;
                let policy = axiom::sandbox::Policy {
                    read: vec![home.into(), executable.clone()],
                    write: vec![],
                    network: false,
                };
                let (mut child, _guard) =
                    axiom::sandbox::spawn_in(cli, &policy, sandbox_home.path()).unwrap();
                let mut stdout = Vec::new();
                let mut stderr = Vec::new();
                let mut errors = child.stderr.take().unwrap();
                let drain = std::thread::spawn(move || {
                    errors.read_to_end(&mut stderr).unwrap();
                    stderr
                });
                child.stdin.take();
                child.stdout.take().unwrap().read_to_end(&mut stdout).unwrap();
                (child.wait().unwrap(), stdout, drain.join().unwrap())
            } else {
                let output = cli.output().unwrap();
                (output.status, output.stdout, output.stderr)
            };
            let plan=serde_json::from_slice::<serde_json::Value>(&stdout).ok();
            assert!(status.success() && plan.is_some_and(|v| v["dry_run"] == true && v["effects"].as_array().is_some_and(|a| !a.is_empty())), "{args:?} must return an explicit read-only effects plan (sandbox: {isolate}): {}", String::from_utf8_lossy(&stderr));
            unchanged &= tree(home)==before;
            offline &= listener.accept().is_err_and(|e|e.kind()==std::io::ErrorKind::WouldBlock);
        }
    }
    if let Err(reason)=sandbox {eprintln!("sandbox layer NOT_RUN: {reason}");}
    (unchanged, offline)
}

#[test]
fn dry_run_writes_nothing() {assert!(preview_cases().0, "preview changed the fixture home, store or repository");}
#[test]
fn dry_run_makes_no_network_call() {assert!(preview_cases().1, "a preview connected to the recording listener");}

#[test]
fn data_home_falls_back_to_axiom_home() {
    const PROBE: &str = "AXIOM_TEST_DATA_HOME_PROBE";
    if let Some(home) = std::env::var_os(PROBE) {
        assert_eq!(axiom::base::data_home().ok(), Some(home.into()), "data home must resolve from AXIOM_HOME alone");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "data_home_falls_back_to_axiom_home"])
        .env_remove("AXIOM_DATA_HOME")
        .env_remove("CLAUDE_PLUGIN_DATA")
        .env(PROBE, home.path())
        .env("AXIOM_HOME", home.path())
        .output()
        .unwrap();
    assert!(out.status.success(), "data home must resolve from AXIOM_HOME alone: {}", String::from_utf8_lossy(&out.stdout));
}

#[test]
fn default_data_home_guard_reports_the_caller() {
    const PROBE: &str = "AXIOM_TEST_DEFAULT_HOME_PROBE";
    if let Some(probe) = std::env::var_os(PROBE) {
        let (result, line) = if probe == "config" {
            (axiom::base::axiom_home(), line!())
        } else {
            (axiom::base::data_home(), line!())
        };
        let error = result.expect_err("test home guard must reject this home resolution");
        assert_eq!(error.kind, "default_home_forbidden");
        assert!(
            error.message.replace('\\', "/").contains(&format!("tests/cli.rs:{line}:")),
            "test home guard must name the caller: {error}"
        );
        return;
    }
    let profile = common::temp();
    let explicit = common::temp();
    let real_home = profile.path().join(".axiom");
    let cases = [
        ("unset", None, None),
        ("empty", Some(std::path::PathBuf::new()), None),
        ("user profile", Some(profile.path().into()), None),
        ("default path", Some(real_home.clone()), None),
        ("default subtree", Some(real_home.join("scratch")), None),
        ("parent component", Some(profile.path().join("missing/../.axiom")), None),
        ("data override", Some(explicit.path().into()), Some(("AXIOM_DATA_HOME", explicit.path()))),
    ];
    for resolver in ["config", "data"] {
        for (label, home, data_override) in &cases {
            check(resolver, label, home.as_deref(), *data_override, profile.path());
        }
    }
    check("data", "plugin data points home", Some(explicit.path()), Some(("CLAUDE_PLUGIN_DATA", &real_home)), profile.path());
    #[cfg(unix)]
    {
        std::fs::create_dir(&real_home).unwrap();
        let alias = explicit.path().join("alias");
        std::os::unix::fs::symlink(&real_home, &alias).unwrap();
        check("config", "symlink to default subtree", Some(&alias.join("scratch")), None, profile.path());
    }

    fn check(resolver: &str, label: &str, home: Option<&std::path::Path>, override_env: Option<(&str, &std::path::Path)>, profile: &std::path::Path) {
        let mut child = axiom::base::proc::cmd(std::env::current_exe().unwrap());
        child
            .args(["--exact", "default_data_home_guard_reports_the_caller"])
            .env(PROBE, resolver)
            .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
            .env("HOME", profile)
            .env("USERPROFILE", profile)
            .env_remove("AXIOM_DATA_HOME")
            .env_remove("CLAUDE_PLUGIN_DATA")
            .env_remove("AXIOM_HOME");
        if let Some(home) = home {
            child.env("AXIOM_HOME", home);
        }
        if let Some((variable, path)) = override_env {
            child.env(variable, path);
        }
        let output = child.output().unwrap();
        assert!(
            output.status.success(),
            "guarded {resolver} home for {label}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
    }
}

#[test]
fn default_home_guard_refuses_storage_before_creating_state() {
    let profile = tempfile::tempdir().unwrap();
    let explicit = tempfile::tempdir().unwrap();
    let mut child = axiom::base::proc::cmd(env!("CARGO_BIN_EXE_axiom"));
    child
        .args(["storage", "--json"])
        .env("HOME", profile.path())
        .env("USERPROFILE", profile.path())
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env_remove("AXIOM_HOME")
        .env_remove("AXIOM_DATA_HOME")
        .env_remove("CLAUDE_PLUGIN_DATA");
    let output = child.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr).replace('\\', "/");
    assert!(
        !output.status.success() && stderr.contains("src/cli/storage.rs:"),
        "storage must reject the implicit config home and identify its caller: {stderr}"
    );
    let default = profile.path().join(".axiom");
    assert!(!default.exists(), "the rejected command must leave the default home untouched");

    let output = child.env("AXIOM_HOME", explicit.path()).output().unwrap();
    assert!(
        output.status.success() && explicit.path().join("storage/ledger.sqlite3").is_file(),
        "the guard must permit an explicitly configured home: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = child.env_remove("AXIOM_HOME").env_remove("AXIOM_TEST_FORBID_DEFAULT_HOME").output().unwrap();
    assert!(
        output.status.success() && default.join("storage/ledger.sqlite3").is_file(),
        "normal default resolution must still work: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn offered_generation_accept_requires_retained_pass() {
    use std::{fs, path::Path};
    use serde_json::json;

    let home = common::temp();
    let repo = home.path().join("repo");
    let store = home.path().join("orchestrate/prove");
    let inherited = home.path().join("orchestrate/other");
    fs::create_dir_all(repo.join(".axiom")).unwrap();
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("units.tsv"), "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\n").unwrap();

    let git = |args: &[&str]| {
        let output = axiom::base::proc::cmd("git").current_dir(&repo).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    };
    git(&["init", "-q"]);
    git(&["-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
        "commit", "--allow-empty", "-qm", "fixture"]);

    let python = common::python();
    let script = "import json, os, pathlib, sys\nif sys.argv[1] == 'evidence':\n pathlib.Path(os.environ['AXIOM_VERIFY_OUT'], 'proof').write_text('observed')\n print(json.dumps({'end_state':'open','writes':False}))\n";
    let command = |stage| json!([python, "-I", "-c", script, stage]);
    let mut declaration = json!({
        "mode":"change", "surface":"cli", "artifact":"proof",
        "features":{"open":{"name":"Open","purpose":"Open","entry":"Run open"}},
        "commands":{"launch":command("launch"), "doctor":command("doctor"),
            "drive":command("drive"), "evidence":command("evidence"), "cleanup":command("cleanup")}
    });
    let spec = repo.join(".axiom/verify-project.json");
    // Derive the acceptance command from the harness offer before the driver is present.
    let offered = axiom::verify_harness::generation_module(&repo).unwrap().unwrap();
    fs::write(store.join("modules.md"), &offered).unwrap();
    let module = axiom::orch::parse_map(&offered).unwrap().modules.remove(0);
    assert_eq!(module.accept_command, "axiom orch setup prove --repo .");
    fs::write(&spec, declaration.to_string()).unwrap();
    let seed = axiom::cli::setup::start(&inherited, &repo).unwrap();
    assert!(seed.iter().any(|status| status.id == "verify-harness" && status.state == "succeeded"), "{seed:?}");
    let other = home.path().join("orchestrate/conflicting");
    let spec = repo.join(".axiom/verify/driver.json");


    let executable = Path::new(env!("CARGO_BIN_EXE_axiom"));
    let path = std::env::join_paths(std::iter::once(executable.parent().unwrap().to_owned())
        .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap()))).unwrap();
    let entry = |args: &[&str], inherited_store: Option<&Path>| {
        let mut cmd = axiom::base::proc::cmd(executable);
        common::set_home(&mut cmd, home.path()).current_dir(&repo)
            .env("PATH", &path).env_remove("ORCH_STORE")
            .arg("orch").arg("--store").arg(&store).args(args);
        if let Some(inherited) = inherited_store {
            cmd.env("ORCH_STORE", inherited);
        }
        cmd.output().unwrap()
    };
    let args = ["accept", &module.id, "--repo", "."];
    for source in [None, Some(other.as_path())] {
        let out = entry(&args, source);
        assert!(out.status.success(), "offered ACCEPT must run setup prove: {out:?}");
        let retained = axiom::verify_harness::proof(&store).unwrap().unwrap();
        assert_eq!(retained["e04_proof"]["status"], "PASS");
        assert!(!other.join("verify/proof.json").exists());
    }
    let doctor = declaration["commands"]["doctor"].take();
    fs::write(&spec, declaration.to_string()).unwrap();
    assert!(!entry(&args, None).status.success(), "ACCEPT must refuse a missing journey stage");
    declaration["commands"]["doctor"] = doctor;
    declaration["commands"]["evidence"] = json!([python, "-c", "raise SystemExit(2)"]);
    fs::write(&spec, declaration.to_string()).unwrap();
    assert!(!entry(&args, None).status.success(), "ACCEPT must refuse a failing journey");
    let ordinary = entry(&["setup", "start", "--repo", "."], None);
    assert!(ordinary.status.success(), "setup start must still return its status list");
    assert!(serde_json::from_slice::<serde_json::Value>(&ordinary.stdout).unwrap().is_array());

    declaration["commands"]["evidence"] = json!([
        python, "-I", "-c", script.replace("'end_state':'open'", "'end_state':''"), "evidence"
    ]);
    fs::write(&spec, declaration.to_string()).unwrap();
    assert!(!entry(&args, None).status.success(), "ACCEPT must refuse an invalid journey observation");
    fs::rename(repo.join(".axiom/verify"), home.path().join("missing-harness-fixture")).unwrap();
    fs::remove_file(repo.join(".axiom/verify-project.json")).unwrap();
    assert!(!entry(&args, None).status.success(), "ACCEPT must refuse when the harness is absent");
}
