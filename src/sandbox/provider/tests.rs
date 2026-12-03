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
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::Storage::FileSystem::GetTempPathW;
        let mut wide = [0; 32768];
        let len = unsafe { GetTempPathW(wide.len() as u32, wide.as_mut_ptr()) } as usize;
        assert!(len > 0 && len < wide.len());
        let temp = PathBuf::from(std::ffi::OsString::from_wide(&wide[..len]));
        let configured = PathBuf::from(env::var_os("TMPDIR").unwrap());
        assert!(fs::write(configured.join("sandbox-tmp-probe"), "fixture").is_ok(),
            "the requested provider temp directory must be writable");
        let local = PathBuf::from(env::var_os("LOCALAPPDATA").unwrap());
        let relocated = temp.starts_with(local);
        let configured = temp.components().eq(configured.components());
        assert!(relocated || configured, "GetTempPathW escaped the provider runtime");
        let result = fs::write(temp.join("sandbox-tmp-probe"), "fixture");
        assert!(result.is_ok(),
            "GetTempPathW directory is not writable: {result:?} (below relocated LOCALAPPDATA: {relocated})");
    }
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
    let mut child = launch(Provider::Codex, &command, &[], &scope, Confinement::Required, None).unwrap();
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

#[cfg(windows)]
#[test]
fn python_fixture_runs_in_the_windows_sandbox() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let scope = proc::ReadScope::new(home.path(), repo.path());
    let command = [
        env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| "python".into()),
        "-I".into(),
        "-c".into(),
        "print('sandbox Python fixture')".into(),
    ];
    let mut child = launch(Provider::Codex, &command, &[], &scope, Confinement::Required, None)
        .expect("launch the Python test fixture inside the Windows sandbox");
    assert!(child.guard.opted_out_reason().is_none());
    let mut output = String::new();
    child
        .process
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut output)
        .unwrap();
    assert!(child.process.wait().unwrap().success());
    assert_eq!(output.trim(), "sandbox Python fixture");
}

#[cfg(windows)]
#[test]
fn oversized_provider_executable_is_cached_across_launches() {
    use std::io::{Seek, SeekFrom};
    use std::time::{Duration, SystemTime};

    const PROBE: &str = "provider-cache-probe";
    if Path::new(PROBE).is_file() {
        let program = env::current_exe().unwrap();
        assert!(
            File::options().write(true).create_new(true).open(program.with_file_name("unexpected.exe")).is_err(),
            "the AppContainer must not be able to modify the cached executable"
        );
        println!("provider-executable={}", program.display());
        return;
    }

    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    let repo = fixture.path().join("repo");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&repo).unwrap();
    fs::write(repo.join(PROBE), b"probe").unwrap();

    let program = fixture.path().join("fake-provider.exe");
    fs::copy(env::current_exe().unwrap(), &program).unwrap();
    let limit = 256 * 1024 * 1024;
    let source = File::options().write(true).open(&program).unwrap();
    source.set_len(source.metadata().unwrap().len().max(limit + 1)).unwrap();
    drop(source);

    let mut scope = proc::ReadScope::new(&home, &repo);
    scope.files.push(repo.join(PROBE));
    let argv = [
        program.to_string_lossy().into_owned(),
        "--exact".into(),
        "sandbox::provider::tests::oversized_provider_executable_is_cached_across_launches".into(),
        "--nocapture".into(),
    ];
    let run = || {
        let launched = launch(Provider::Codex, &argv, &[], &scope, Confinement::Required, None);
        assert!(
            launched.is_ok(),
            "the sandbox must launch a provider executable above the 256 MiB data limit: {:?}",
            launched.as_ref().err()
        );
        let mut child = launched.unwrap();
        assert!(child.guard.opted_out_reason().is_none());
        let mut output = String::new();
        child.process.stdout.take().unwrap().read_to_string(&mut output).unwrap();
        assert!(child.process.wait().unwrap().success(), "{output}");
        PathBuf::from(
            output.lines().find_map(|line| line.split_once("provider-executable=").map(|(_, path)| path))
                .expect("the sandbox child must report its executable"),
        )
    };

    let first = run();
    assert!(first.canonicalize().unwrap().starts_with(home.join("sandbox/provider-binaries").canonicalize().unwrap()), "expected a persistent Axiom cache entry, got {first:?}");
    let original_write_time = fs::metadata(&program).unwrap().modified().unwrap();
    let marker = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    File::options().write(true).open(&first).unwrap()
        .set_modified(marker).unwrap();
    assert_eq!(run(), first, "unchanged content must reuse the same cache entry");
    assert_eq!(fs::metadata(&first).unwrap().modified().unwrap(), marker,
        "a warm launch must not copy over the cached executable");

    let mut source = File::options().write(true).open(&program).unwrap();
    source.seek(SeekFrom::End(-1)).unwrap();
    source.write_all(&[1]).unwrap();
    source.set_modified(original_write_time).unwrap();
    drop(source);
    assert_ne!(run(), first, "changed bytes must refresh the cache even with the same size and mtime");

    fs::write(home.join("config.toml"), "[sandbox]\nmax_input_bytes = 1\n").unwrap();
    assert!(
        launch(Provider::Codex, &argv, &[], &scope, Confinement::Required, None)
            .is_err_and(|err| err.kind == "sandbox_input_limit_exceeded"),
        "declared launch data must still consume the input budget"
    );
}
