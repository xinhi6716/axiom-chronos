use crate::desktop::{composer, palette};
use std::{fs, path::Path};

#[test]
fn split_keeps_the_previous_overlay_exports() {
    let _ = (
        composer::Composer::new,
        composer::Blocked::reason,
        composer::IgnoreRules::parse,
        composer::IgnoreRules::ignored,
        composer::asks_before_discarding,
        composer::glob,
        composer::mention_at,
        composer::mention_insert,
        composer::mention_span_for,
        composer::parse_status,
        composer::parse_turns,
        composer::rank_paths,
        composer::recent_projects,
        composer::request,
        composer::validate,
        composer::walk,
    );
    let _: Option<(composer::FolderCheck, composer::Head, composer::Ready, composer::PathHit)> =
        None;
    let listing: composer::Listing = composer::listing_from_files(["notes.md"], 1);
    assert_eq!(listing.entries, ["notes.md"]);
    let _ = (
        palette::Palette::new,
        palette::Palette::overlay,
        palette::Palette::open,
        palette::Palette::show_shortcuts,
        palette::Palette::close,
        palette::Palette::type_query,
        palette::Palette::choose_selected,
        palette::fuzzy,
        palette::mark_ranges,
        palette::marked,
        palette::goal_lead,
        palette::index,
        palette::remap_hits,
        palette::search,
        palette::global_bindings,
        palette::keys_of,
        palette::in_area,
        palette::overlay_rows,
        palette::key_cap,
        palette::menu::context_menu,
        palette::menu::append_read_actions,
        palette::T,
        palette::LIMIT,
        palette::SYNC_LIMIT,
    );
    let _: &[palette::Shortcut] = palette::SHORTCUTS;
    let _: Option<(palette::Overlay, palette::PaletteEvent, palette::Target, palette::Command)> =
        None;
    let _: Option<(palette::Match, palette::Kind, palette::Item, palette::IconKind, palette::Hit)> =
        None;
}

#[test]
fn overlay_sources_are_at_most_800_lines() {
    fn check(path: &Path) {
        if path.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                check(&entry.unwrap().path());
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let lines = fs::read_to_string(path).unwrap().lines().count();
            assert!(lines <= 800, "{} has {lines} lines, maximum 800", path.display());
        }
    }

    let desktop = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/desktop");
    for path in ["composer.rs", "palette.rs", "composer", "palette"] {
        check(&desktop.join(path));
    }
}
