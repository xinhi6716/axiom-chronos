#[path = "png_support/mod.rs"]
mod png_support;
#[path = "release_support/mod.rs"]
mod release_support;

const CASES: [(&str, &str, &str, &str); 19] = [
    ("run", "live", "en", "dark"),
    ("run", "live", "zh-TW", "light"),
    ("run", "empty", "en", "dark"),
    ("wishes", "live", "en", "dark"),
    ("usage", "live", "en", "dark"),
    ("usage", "error", "en", "dark"),
    ("memory", "live", "en", "dark"),
    ("settings", "live", "en", "dark"),
    ("settings", "live", "zh-TW", "light"),
    ("dialog.composer", "live", "en", "dark"),
    ("dialog.control", "live", "en", "dark"),
    ("focus.checklist", "live", "en", "dark"),
    ("mini", "live", "en", "dark"),
    ("session", "live", "en", "dark"),
    ("run", "live", "zh-TW", "dark"),
    ("wishes", "live", "zh-TW", "dark"),
    ("usage", "live", "zh-TW", "dark"),
    ("memory", "live", "zh-TW", "dark"),
    ("settings", "live", "zh-TW", "dark"),
];

#[cfg(windows)]
#[test]
#[ignore]
fn capture_polish_audit_set() {
    let out = std::path::PathBuf::from(
        std::env::var_os("DESK_POLISH_OUT").expect("DESK_POLISH_OUT names the output folder"),
    );
    std::fs::create_dir_all(&out).expect("output folder");
    let requested = std::env::var_os("DESK_POLISH_EXE");
    let exe = release_support::evidence_exe(
        &release_support::repo(),
        requested.as_deref().map(std::path::Path::new),
        release_support::candidate_build,
    ).expect("release executable");
    let only = std::env::var("DESK_POLISH_ONLY").unwrap_or_default();
    let mut failures = Vec::new();
    for (view, state, lang, theme) in CASES {
        if !only.is_empty() && !only.split(',').any(|v| v == view) {
            continue;
        }
        let home = release_support::isolated_home();
        let app = png_support::launch(&exe, home.path(), view, state, lang, theme, (1100, 700));
        match png_support::capture(&app) {
            Ok(image) => {
                let name = format!("{view}.{state}.{lang}.{theme}.png");
                std::fs::write(out.join(name), image.encode().expect("encode PNG")).expect("write PNG");
            }
            Err(e) => failures.push(format!("{view}/{state}/{lang}/{theme}: {e}")),
        }
        if let Err(e) = app.finish() {
            failures.push(format!("{view}/{state}/{lang}/{theme} finish: {e}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
