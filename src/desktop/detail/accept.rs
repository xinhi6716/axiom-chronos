use super::*;
use std::prelude::v1::test;

fn production() -> String {
    let source = include_str!("../detail.rs");
    let end = source.find("#[cfg(test)]").expect("test boundary");
    assert!(end > source.find("fn render").expect("render"));
    [&source[..end], include_str!("../wishes/detail/documents.rs"), include_str!("../wishes/detail/render.rs")].join("\n")
}

fn literal_size_or_radius_hits(source: &str) -> usize {
    ["text_size(px(", "rounded(px(", ".px(px(", ".gap(px(", ".mt(px("].iter().map(|pattern| source.matches(pattern).count()).sum()
}

#[test]
fn theme_sizes_and_radii_have_no_pixel_literals() {
    assert_eq!(literal_size_or_radius_hits(&production()), 0);
    assert_eq!(literal_size_or_radius_hits(".text_size(px(13.)).rounded(px(4.)).px(px(1.)).gap(px(2.)).mt(px(3.))"), 5);
}

#[test]
fn every_button_has_a_tooltip() {
    use composer_super::buttons_without_tooltips;
    assert!(buttons_without_tooltips(&production()).is_empty(), "buttons without tooltip at lines {:?}", buttons_without_tooltips(&production()));
    assert_eq!(buttons_without_tooltips("Button::new(\"missing\").ghost()"), vec![1]);
    assert_eq!(buttons_without_tooltips("Button::new(\"missing\"); Button::new(\"ok\").tooltip(\"tip\")"), vec![1]);
    assert_eq!(buttons_without_tooltips("Button::new(\"ok\").tooltip(\"tip\"); Button::new(\"missing\"); div().tooltip(\"unrelated\")"), vec![1]);
}

#[test]
fn stable_ids_and_clipboard_tooltip_are_present() {
    let source = production();
    for id in ["detail-back", "unit-module", "doc-copy", "doc-open", "doc-open-full", "need-resume", "unit-row", "module-row"] {
        assert!(source.contains(&format!("\"{id}\"")), "missing id {id}");
    }
    let start = source.find("CopyButton::new((\"doc-copy\"").expect("doc-copy button");
    assert!(composer_super::builder_expression(&source[start..]).contains("copy_tip"));
}

#[test]
fn comment_button_is_localized() {
    let source = production();
    assert!(source.contains("Button::new(\"detail-comment\","));
    assert!(source.contains("Comment on this item"));
    for (page, next) in [("    pub(super) fn unit_page(", "    pub(super) fn tab_body("), ("    pub(super) fn module_page(", "    pub(super) fn contract_section(")] {
        let body = source.split_once(page).expect("page").1.split_once(next).expect("page end").0;
        assert!(body.contains("comment_button("), "{page} must call comment_button");
    }
    assert!(source.contains("address_interjection"));
    assert!(source.contains("subject_of"));
    assert!(TABLE.iter().any(|(en, zh)| *en == "Comment on this item" && !zh.is_empty()));
}

mod composer_super {
    use std::prelude::v1::test;

    fn production(source: &str) -> &str {
        source.split_once("#[cfg(test)]").expect("test boundary").0
    }

    fn literal_hits(source: &str) -> usize {
        ["text_size(px(", "rounded(px("].iter().map(|pattern| source.matches(pattern).count()).sum()
    }

    pub(super) fn builder_expression(source: &str) -> &str {
        let mut depth = 0usize;
        let mut quoted = false;
        let mut escaped = false;
        let mut end = source.len();
        for (offset, ch) in source.char_indices() {
            if quoted {
                if escaped { escaped = false; }
                else if ch == '\\' { escaped = true; }
                else if ch == '"' { quoted = false; }
                continue;
            }
            match ch {
                '"' => quoted = true,
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth > 0 => depth -= 1,
                ')' | ']' | '}' | ',' | ';' if depth == 0 => { end = offset; break; }
                _ => {}
            }
        }
        &source[..end]
    }

    pub(super) fn buttons_without_tooltips(source: &str) -> Vec<usize> {
        source.match_indices("Button::new(").filter(|(start, _)| {
            source[..*start].chars().next_back().is_none_or(|ch| !ch.is_alphanumeric() && ch != '_')
        }).filter_map(|(start, _)| {
            let builder = builder_expression(&source[start..]);
            (!builder.contains(".tooltip(") && !builder.contains(".tooltip_with_action("))
                .then_some(source[..start].bytes().filter(|&byte| byte == b'\n').count() + 1)
        }).collect()
    }

    #[test]
    fn composer_and_switch_use_theme_sizes_and_radii() {
        for source in [concat!(include_str!("../composer/render.rs"), include_str!("../composer.rs")), include_str!("../superswitch.rs")] {
            assert_eq!(literal_hits(production(source)), 0);
        }
        assert_eq!(literal_hits(".text_size(px(13.)).rounded(px(4.))"), 2);
    }

    #[test]
    fn composer_buttons_have_their_own_tooltips() {
        let source = production(concat!(include_str!("../composer/render.rs"), include_str!("../composer.rs")));
        assert_eq!(source.matches("Button::new(").count(), 6);
        assert_eq!(buttons_without_tooltips(source), Vec::<usize>::new());
        assert_eq!(buttons_without_tooltips("Button::new(\"missing\"); Button::new(\"ok\").tooltip(\"tip\")"), vec![1]);
        assert_eq!(buttons_without_tooltips("Button::new(\"ok\").tooltip(\"tip\"); Button::new(\"missing\")"), vec![1]);
    }

    #[test]
    fn sync_restores_the_invoker() {
        let source = production(include_str!("../composer.rs"));
        let sync = source.split_once("    fn sync(").expect("sync").1.split_once("    fn reset(").expect("sync end").0;
        assert!(sync.contains("invoker"));
        assert!(sync.contains(".focus(window, cx)"));
    }
}

#[cfg(test)]
mod cite_tests {
    use super::*;
    use std::prelude::v1::test;

    fn project() -> PathBuf {
        std::env::temp_dir().join("chronos-cite-project")
    }

    fn found(text: &str) -> Vec<(String, Option<u32>, Option<u32>, &str)> {
        find_cites(text).into_iter().map(|c| (c.path.clone(), c.line, c.column, &text[c.range])).collect()
    }

    #[test]
    fn references_are_found_with_their_line_and_column() {
        let text = "改了 src/desktop/mesh.rs:120 和 `tests/a.rs:3:7`，見 docs/app-design.md#L26 與 tests/test_x.py::test_tile.";
        assert_eq!(
            found(text),
            vec![
                ("src/desktop/mesh.rs".to_owned(), Some(120), None, "src/desktop/mesh.rs:120"),
                ("tests/a.rs".to_owned(), Some(3), Some(7), "tests/a.rs:3:7"),
                ("docs/app-design.md".to_owned(), Some(26), None, "docs/app-design.md#L26"),
                ("tests/test_x.py".to_owned(), None, None, "tests/test_x.py::test_tile"),
            ]
        );
        assert_eq!(found("main.rs:12-20 failed")[0].1, Some(12));
        assert_eq!(found(r"see E:\proj\src\lib.rs:9:")[0], (r"E:\proj\src\lib.rs".to_owned(), Some(9), None, r"E:\proj\src\lib.rs:9"));
        let traceback = "  File \"pkg/app.py\", line 42, in main";
        assert_eq!(found(traceback), vec![("pkg/app.py".to_owned(), Some(42), None, "pkg/app.py")]);
        assert_eq!(found("  File \"app.py\", line 7, in x")[0].1, Some(7));
    }

    #[test]
    fn words_that_only_look_like_files_are_not_references() {
        for text in [
            "e.g. this",
            "version v1.2.3 and 2.41s",
            "README.md alone in a sentence",
            "https://example.com/notes/a.html",
            "hf6_study/hf6/core/ is a folder",
            "and/or TCP/IP",
            "~/secret/key.pem",
            "a:b/c.rs",
            "18 passed in 2.41s",
        ] {
            assert!(find_cites(text).is_empty(), "{text}: {:?}", find_cites(text));
        }
    }

    #[test]
    fn only_paths_inside_the_project_resolve() {
        let root = project();
        assert_eq!(resolve_cite("src/a.rs", &root), Ok(root.join("src").join("a.rs")));
        assert_eq!(resolve_cite("./src/../src/a.rs", &root), Ok(root.join("src").join("a.rs")));
        let inside = root.join("tests").join("t.py");
        assert_eq!(resolve_cite(&inside.display().to_string(), &root), Ok(inside));
        for outside in ["../a.rs", "src/../../a.rs", "../chronos-cite-project-evil/a.rs", "~/a.rs"] {
            assert_eq!(resolve_cite(outside, &root), Err(Refusal::Outside), "{outside}");
        }
        let elsewhere = std::env::temp_dir().join("elsewhere").join("x.rs");
        assert_eq!(resolve_cite(&elsewhere.display().to_string(), &root), Err(Refusal::Outside));
        assert_eq!(resolve_cite("src/a.rs", Path::new("relative/project")), Err(Refusal::Outside));
        #[cfg(windows)]
        {
            assert_eq!(resolve_cite(r"C:\Windows\win.ini", &root), Err(Refusal::Outside));
            assert_eq!(resolve_cite("/Windows/win.ini", &root), Err(Refusal::Outside));
            let upper = root.display().to_string().to_uppercase();
            assert!(resolve_cite(&format!(r"{upper}\src\a.rs"), &root).is_ok(), "drive letters and folders ignore case");
        }
    }

    #[test]
    fn opening_checks_the_disk_again() {
        let root = std::env::temp_dir().join(format!("chronos-cite-open-{}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src").join("a.rs"), "fn a() {}\n").unwrap();
        assert_eq!(checked_target("src/a.rs", &root), Ok(root.join("src").join("a.rs")));
        assert_eq!(checked_target("src/gone.rs", &root), Err(Refusal::Missing));
        assert_eq!(checked_target("src", &root), Err(Refusal::Missing), "a folder is not a file to open");
        assert_eq!(checked_target("../a.rs", &root), Err(Refusal::Outside));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn links_carry_the_reference_and_editor_gets_the_line() {
        let cite = Cite { range: 0..0, path: "src/a b#c.rs".into(), line: Some(12), column: Some(4) };
        let url = cite_url(&cite);
        assert!(!url.contains(' ') && !url.contains('(') && !url.contains(')'), "{url}");
        assert_eq!(parse_cite_url(&url), Some(("src/a b#c.rs".to_owned(), Some(12), Some(4))));
        let drive = Cite { range: 0..0, path: r"E:\p\x.rs".into(), line: None, column: None };
        assert_eq!(parse_cite_url(&cite_url(&drive)), Some((r"E:\p\x.rs".to_owned(), None, None)));
        assert_eq!(parse_cite_url("https://example.com"), None);
        assert_eq!(parse_cite_url("chronos-cite:a.rs#x"), None);
        let target = project().join("a.rs");
        assert_eq!(editor_args(&target, Some(12), Some(4)), vec!["-g".to_owned(), format!("{}:12:4", target.display())]);
        assert_eq!(editor_args(&target, None, Some(4)), vec!["-g".to_owned(), target.display().to_string()]);
    }

    #[test]
    fn markdown_links_references_and_leaves_code_links_and_outside_paths_alone() {
        let root = project();
        let text = "改了 src/a.rs:3 與 `tests/b.rs`。\n\n```\nsrc/in_fence.rs:1\n```\n\n[docs](docs/x.md) <https://e.com/a.rs> ../out.rs:2 `not a path`\n";
        let linked = link_markdown(text, &root);
        assert!(linked.contains("[src\\/a\\.rs\\:3](chronos-cite:src/a.rs#3)"), "{linked}");
        assert!(linked.contains("[`tests/b.rs`](chronos-cite:tests/b.rs)"), "{linked}");
        assert!(linked.contains("```\nsrc/in_fence.rs:1\n```"), "fenced code stays as written: {linked}");
        assert!(linked.contains("[docs](docs/x.md)") && linked.contains("<https://e.com/a.rs>"), "{linked}");
        assert!(linked.contains(" ../out.rs:2 ") && !linked.contains("out.rs#2"), "outside paths are not links: {linked}");
        assert!(linked.contains("`not a path`"));
        assert_eq!(link_markdown("no references here.\n", &root), "no references here.\n");
    }

    #[test]
    fn a_log_keeps_its_lines_and_characters_and_gains_links() {
        let root = project();
        let linked = link_plain("FAILED tests/t.py::test_a - *x*\n\n  [2] done", &root);
        assert_eq!(
            linked,
            "FAILED [tests\\/t\\.py\\:\\:test\\_a](chronos-cite:tests/t.py) \\- \\*x\\*\\\n\u{a0}\\\n\u{a0}\u{a0}\\[2\\] done"
        );
    }

    #[test]
    fn review_lookup_changes_only_the_finding_text() {
        let review = r#"{"verdict":"pass","findings":[{"severity":"minor","location":"bridge.rs","evidence":"Original finding","fix":"Leave fix"}]}"#;
        let root = project();
        let identity = review_markdown(review, "Verdict", "No findings.", Some(&root), &str::to_owned).unwrap();
        let translated = review_markdown(review, "Verdict", "No findings.", Some(&root), &|text| {
            assert_eq!(text, "Original finding");
            "白話內容".to_owned()
        }).unwrap();
        assert_eq!(translated, identity.replace("Original finding", "白話內容"));
    }

    #[test]
    fn a_review_finding_shows_its_location_as_a_link() {
        let root = project();
        let review = r#"{"verdict":"pass","findings":[{"severity":"minor","location":"bridge.rs","evidence":"x"},{"severity":"minor","location":"../../etc/passwd.txt"}]}"#;
        let text = review_markdown(review, "Verdict", "No findings.", Some(&root), &str::to_owned).unwrap();
        assert!(text.contains("[`bridge.rs`](chronos-cite:bridge.rs)"), "{text}");
        assert!(text.contains(" `../../etc/passwd.txt`") && !text.contains("passwd.txt)"), "{text}");
        let plain = review_markdown(review, "Verdict", "No findings.", None, &str::to_owned).unwrap();
        assert!(plain.contains(" `bridge.rs`") && !plain.contains("chronos-cite"));
    }
}

#[cfg(test)]
mod system_open_tests {
    use super::system_open_allowed;
    use std::path::Path;
    use std::prelude::v1::test;

    #[test]
    fn programs_and_scripts_are_never_handed_to_the_system() {
        for name in [
            "run.bat", "run.CMD", "tool.exe", "x.com", "x.scr", "x.msi", "x.lnk", "x.ps1", "x.vbs", "x.js", "x.jse",
            "x.wsf", "x.hta", "x.reg", "x.py", "x.sh", "x.jar", "x.url", "x.appref-ms", "x.pif", "noext", "x.md.exe",
            "x.bat.", "x.bat ", "x.txt:evil.bat", "x.",
        ] {
            assert!(!system_open_allowed(Path::new(&format!("C:/proj/{name}"))), "{name}");
        }
    }

    #[test]
    fn plain_text_and_source_files_may_use_the_system_fallback() {
        for name in ["README.md", "notes.TXT", "src/lib.rs", "Cargo.toml", "a.json", "run.log", "b.yaml"] {
            assert!(system_open_allowed(Path::new(&format!("C:/proj/{name}"))), "{name}");
        }
    }
}

#[cfg(test)]
mod linked_tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_language_switch_misses_the_cached_text() {
        let source: SharedString = "VERDICT: pass".into();
        let linked = Linked {
            key: 3,
            tab: DocTab::Review,
            source: source.clone(),
            project: None,
            lang: i18n::Lang::En,
            text: "Verdict".into(),
        };
        assert!(linked.serves(3, DocTab::Review, &source, None, i18n::Lang::En));
        assert!(!linked.serves(3, DocTab::Review, &source, None, i18n::Lang::ZhTw), "the old English text must not be served");
    }
}

#[cfg(test)]
mod bold_tests {
    use super::mend_bold;
    use std::prelude::v1::test;

    #[test]
    fn bold_closed_after_punctuation_before_a_letter_gets_a_space() {
        assert_eq!(mend_bold("**建議：**把檔案拆開"), "**建議：** 把檔案拆開");
        assert_eq!(mend_bold("- **嚴重**（高）與 **建議：**照做"), "- **嚴重**（高）與 **建議：** 照做");
    }

    #[test]
    fn bold_that_already_closes_and_code_stay_as_written() {
        for text in ["**建議：** 把", "**done**，ok", "**a:**\nnext", "`**x：**y`", "```\n**x：**y\n```\n"] {
            assert_eq!(mend_bold(text), text);
        }
    }

    #[test]
    fn double_backtick_spans_and_tilde_fences_are_code() {
        for text in [
            "``**x：**y``",
            "a ``code ` **x：**y`` b",
            "~~~\n**x：**y\n~~~\n",
            "````\n```\n**x：**y\n````\n",
            "~~~~\n~~~\n**x：**y\n~~~~\n",
        ] {
            assert_eq!(mend_bold(text), text, "{text:?}");
        }
        assert_eq!(mend_bold("``a`` **建議：**把"), "``a`` **建議：** 把");
        assert_eq!(mend_bold("~~~\ncode\n~~~\n**建議：**把"), "~~~\ncode\n~~~\n**建議：** 把");
        assert_eq!(mend_bold("```\n~~~\n```\n**建議：**把"), "```\n~~~\n```\n**建議：** 把");
    }
}
