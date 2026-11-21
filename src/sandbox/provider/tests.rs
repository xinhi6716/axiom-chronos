use super::*;
use std::io::{BufRead, Read, Write};

#[test]
fn confined_provider_probe() {
    if !Path::new("declared-fixture.txt").is_file() {
        return;
    }
    let mut target = String::new();
    io::stdin().lock().read_line(&mut target).unwrap();
    let target = Path::new(target.trim());
    let codex = PathBuf::from(env::var_os("CODEX_HOME").unwrap());
    assert!(
        fs::read(codex.join("auth.json")).is_ok_and(|data| data == b"fixture"),
        "the child must receive the declared provider credential"
    );
    assert!(
        !codex.join("unrelated.json").exists(),
        "other home files must not be copied"
    );
    assert!(
        env::var_os("AXIOM_HOME").is_none(),
        "ambient environment must be cleared"
    );
    assert!(fs::read("declared-fixture.txt").is_ok_and(|data| data == b"selected"));
    assert!(!Path::new("undeclared.txt").exists());
    assert!(fs::write("declared-fixture.txt", "unexpected").is_err());
    assert!(
        fs::read(target).is_err(),
        "the fake must not read an outside file"
    );
    assert!(
        fs::write(target, "unexpected").is_err(),
        "the fake must not overwrite an outside file"
    );
    assert!(fs::write(codex.join("runtime-not-published.json"), "runtime").is_ok());
}

#[test]
fn provider_stages_credentials_and_cleans_private_runtime() {
    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    let repo = fixture.path().join("repo");
    let auth = home.join(".codex");
    fs::create_dir_all(&auth).unwrap();
    fs::create_dir(&repo).unwrap();
    fs::write(auth.join("auth.json"), "fixture").unwrap();
    fs::write(auth.join("unrelated.json"), "unrelated").unwrap();
    fs::write(repo.join("declared-fixture.txt"), "selected").unwrap();
    fs::write(repo.join("undeclared.txt"), "undeclared").unwrap();
    let outside = fixture.path().join("outside");
    fs::write(&outside, "untouched").unwrap();

    drop(Stage::create(&home).unwrap());
    let stale_path = home.join("sandbox/provider-staging/launch-interrupted");
    fs::create_dir(&stale_path).unwrap();
    fs::write(stale_path.join("lease"), "").unwrap();
    fs::write(stale_path.join("interrupted-copy"), "fixture").unwrap();
    let mut scope = proc::ReadScope::new(&home, &repo);
    scope.files.push(repo.join("declared-fixture.txt"));
    let command = [
        env::current_exe().unwrap().to_string_lossy().into_owned(),
        "--exact".into(),
        "sandbox::provider::tests::confined_provider_probe".into(),
    ];
    let mut child = launch(Provider::Codex, &command, &[], &scope, None).unwrap();
    assert!(
        !stale_path.exists(),
        "an abandoned provider stage must be recovered"
    );
    assert!(child.guard.opted_out_reason().is_none());
    writeln!(child.process.stdin.take().unwrap(), "{}", outside.display()).unwrap();
    let mut output = String::new();
    child
        .process
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut output)
        .unwrap();
    let status = child.process.wait().unwrap();
    assert!(status.success() && output.contains("1 passed"), "{output}");
    drop(child);
    assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");
    assert_eq!(
        fs::read_to_string(auth.join("auth.json")).unwrap(),
        "fixture"
    );
    assert!(!auth.join("runtime-not-published.json").exists());
    assert!(fs::read_dir(home.join("sandbox/provider-staging"))
        .unwrap()
        .all(|entry| entry.unwrap().file_name() == "lock"));
}
