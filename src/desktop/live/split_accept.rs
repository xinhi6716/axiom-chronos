use super::*;
use crate::desktop;
use gpui_kit::AppContext;
use std::fs;

fn rust_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
    files.sort();
    files
}

#[test]
fn exactly_one_service_background() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/desktop");
    let definitions: Vec<_> = rust_files(&root)
        .into_iter()
        .filter(|file| {
            fs::read_to_string(file).unwrap().lines().any(|line| {
                let mut words = line.split_whitespace();
                words.any(|word| word == "struct") && words.next() == Some("ServiceBackground")
            })
        })
        .collect();
    assert_eq!(
        definitions,
        [root.join("ux/real/background.rs")],
        "only the production wiring adapter defines ServiceBackground"
    );
}

#[test]
fn split_files_fit_the_source_budget() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/desktop");
    let mut files = vec![root.join("live.rs"), root.join("ornament.rs")];
    for dir in ["live", "ornament", "ux/real/wiring"] {
        let path = root.join(dir);
        if path.is_dir() {
            files.extend(rust_files(&path));
        }
    }
    let oversized: Vec<_> = files
        .iter()
        .filter_map(|path| {
            let lines = fs::read_to_string(path).unwrap().lines().count();
            (lines > 800).then_some((path, lines))
        })
        .collect();
    assert!(oversized.is_empty(), "desktop split exceeds 800 lines: {oversized:?}");
}

#[test]
fn public_live_entry_points_resolve() {
    let _: fn(Entity<AppState>, PathBuf, &mut App) = connect;
    let _: fn(Entity<AppState>, PathBuf, Option<PathBuf>, &mut App) = desktop::connect_service;
    let _: fn(&Path, &mut AppState) -> Res<()> = smoke_read;
}

#[test]
fn connect_service_uses_the_installed_background() {
    use desktop::ux::{real::wiring, seams::FakeBackground};

    let home = tempfile::tempdir().unwrap();
    pools_refresh::with_app(move |cx| {
        cx.set_global(desktop::settings::Store::at(None));
        let background = Arc::new(FakeBackground::new(true));
        let mut state = desktop::demo::state();
        state.ux.seams = wiring::production(home.path(), home.path());
        state.ux.seams.background = Some(background.clone());
        let state = cx.new(|_| state);
        connect_service(state.clone(), home.path().into(), None, cx);

        let state = state.read(cx);
        state.backend.as_ref().unwrap().shutdown(Duration::from_secs(5));
        let installed = state.ux.seams.background.as_ref().unwrap();
        let _ = installed.detach(&["connected-wish".into()]);
        assert_eq!(
            background.detached(),
            ["connected-wish"],
            "connect_service preserves the background selected by wiring"
        );
        assert_eq!(
            state.backend.as_ref().unwrap().quit_service(true).unwrap_err().kind,
            "unsupported",
            "the backend routes quit through the same installed background"
        );
        assert!(desktop::shell::service_backed(state));
    });
}
