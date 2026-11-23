use crate::desktop::mesh::{Mesh, TitleSource, visual_test_support};
use crate::desktop::model::AppState;
use crate::desktop::ornament::Box2;
use gpui_kit::{Context, Entity, Global, Render, Window};
use std::{fs, path::Path};

#[test]
fn mesh_files_stay_within_800_lines() {
    fn check(path: &Path, oversized: &mut Vec<String>) {
        if path.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                check(&entry.unwrap().path(), oversized);
            }
        } else {
            let lines = fs::read_to_string(path).unwrap().lines().count();
            if lines > 800 {
                oversized.push(format!("{} ({lines} lines)", path.display()));
            }
        }
    }

    let desktop = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/desktop");
    let mut oversized = Vec::new();
    check(&desktop.join("mesh.rs"), &mut oversized);
    check(&desktop.join("mesh"), &mut oversized);
    oversized.sort();
    assert!(oversized.is_empty(), "mesh files must be at most 800 lines: {oversized:?}");
}

#[test]
fn pre_split_public_items_resolve() {
    fn needs_global<T: Global>() {}
    fn needs_render<T: Render>() {}

    needs_global::<TitleSource>();
    needs_render::<Mesh>();
    let _: fn(Entity<AppState>, &mut Window, &mut Context<Mesh>) -> Mesh = Mesh::new;
    let TitleSource(_) = TitleSource(std::rc::Rc::new(|_, title| (title.clone(), None)));
    let visual_test_support::Scene {
        labels: _,
        nodes: _,
        module_list: _,
        tooltips: _,
        zoom: _,
    } = visual_test_support::demo_scene((800.0, 600.0), [(24.0, 12.0); 4], (260.0, 220.0));
    let _ = visual_test_support::place_tip(
        (100.0, 100.0),
        Box2 { x: 80.0, y: 80.0, w: 30.0, h: 30.0 },
        (800.0, 600.0),
        (120.0, 60.0),
        &[],
    );
}
