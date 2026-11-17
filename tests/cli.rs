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
    let mut unchanged=true;
    let mut offline=true;
    let sandbox = axiom::sandbox::available();
    for args in DESTRUCTIVE_ORCH {
        for isolate in [false,true] {
            if isolate && sandbox.is_err() {continue;}
            let mut cli=Command::new(env!("CARGO_BIN_EXE_axiom"));
            cli.current_dir(&repo).env("AXIOM_HOME",home).env("AXIOM_DATA_HOME",home).env("ORCH_STORE",&store)
                .env("HTTP_PROXY",&remote).env("HTTPS_PROXY",&remote).env("ALL_PROXY",&remote).env("GH_HOST",&address)
                .args(["orch","--json"]).args(*args).arg("--dry-run");
            let _guard=if isolate {Some(axiom::sandbox::readonly(&mut cli,&axiom::sandbox::Policy{read:vec![home.into()],write:vec![],network:false}).unwrap())}else{None};
            let out=cli.output().unwrap();
            let plan=serde_json::from_slice::<serde_json::Value>(&out.stdout).ok();
            assert!(out.status.success() && plan.is_some_and(|v| v["dry_run"] == true && v["effects"].as_array().is_some_and(|a| !a.is_empty())), "{args:?} must return an explicit read-only effects plan: {}", String::from_utf8_lossy(&out.stderr));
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
