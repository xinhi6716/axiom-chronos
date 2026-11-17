#[path = "session/render_cases.rs"]
mod render_cases;
#[path = "session/run_cases.rs"]
mod run_cases;

#[test]
fn batch_launch_without_pilot_record_refused() {
    use axiom::{
        base::Res,
        goal,
        session::launch::{launch, LaunchSpec},
        storage::preflight::{Kind, Probe},
    };
    use std::path::Path;
    struct Plenty;
    impl Probe for Plenty {
        fn volume(&self, _: &Path) -> Res<String> {
            Ok("test".into())
        }
        fn free_bytes(&self, _: &Path) -> Res<u64> {
            Ok(u64::MAX)
        }
    }
    let home = tempfile::tempdir().unwrap();
    goal::open(home.path(), "s", "batch", home.path().to_str()).unwrap();
    let spec = LaunchSpec {
        kind: Kind::Batch,
        session: Some("s".into()),
        cwd: home.path().into(),
        argv: vec![home
            .path()
            .join("nonexistent-command")
            .display()
            .to_string()],
        need_bytes: Some(1),
        marker_file: None,
        progress_file: None,
        register: vec![],
    };
    let result = launch(home.path(), &Plenty, &spec);
    assert!(
        matches!(result, Err(e) if e.kind == "pilot_required"),
        "a detached batch needs a clean engine-recorded pilot before spawn"
    );
}
