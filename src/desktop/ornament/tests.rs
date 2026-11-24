use super::*;
// Named, because the glob above also brings in gpui's own `test` macro.
use std::prelude::v1::test;

#[test]
fn backdrop_is_fixed_and_keeps_stars_faint() {
    for dark in [false, true] {
        let layers = backdrop_layers(1200.0, 900.0, dark);
        assert_eq!(layers, backdrop_layers(1200.0, 900.0, dark));
        assert_eq!(layers.stars, star_field(1200.0, 900.0));
        assert!(!layers.stars.is_empty());
        assert!(layers
            .stars
            .iter()
            .all(|s| s.alpha > 0.0 && s.alpha < STAR_MAX_ALPHA));
        assert!(layers.glow_alpha > 0.0 && layers.glow_alpha < 1.0);
        assert!(layers.vignette_alpha > 0.0 && layers.vignette_alpha < 1.0);
    }
}

#[test]
fn backdrop_centre_preserves_text_contrast() {
    let luminance = |c: Rgba| {
        let linear = |v: f32| {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    };
    let contrast = |a: Rgba, b: Rgba| {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    };
    assert!(contrast(rgb(0x000000).into(), rgb(0xffffff).into()) > 4.5);
    let themes = super::super::theme::both();
    let dark = themes
        .iter()
        .find(|t| t.canvas.l < 0.5)
        .expect("dark theme");
    let light = themes
        .iter()
        .find(|t| t.canvas.l >= 0.5)
        .expect("light theme");
    for (t, dark) in [(dark, true), (light, false)] {
        let a = backdrop_layers(1200.0, 900.0, dark).glow_alpha;
        let (canvas, glow) = (Rgba::from(t.canvas), Rgba::from(t.gold));
        let bg = Rgba {
            r: glow.r * a + canvas.r * (1.0 - a),
            g: glow.g * a + canvas.g * (1.0 - a),
            b: glow.b * a + canvas.b * (1.0 - a),
            a: 1.0,
        };
        for fg in [t.text, t.muted] {
            let ratio = contrast(Rgba::from(fg), bg);
            assert!(ratio >= 4.5, "dark={dark}, {fg:?}: {ratio}");
        }
        assert_ne!(bg, canvas);
    }
}

#[test]
fn typography_respects_latin_chinese_and_mixed_text() {
    assert_eq!(section_caps("alpha 12"), "ALPHA 12");
    assert_eq!(section_caps("中文"), "中文");
    assert_eq!(section_caps("中a文2é"), "中A文2é");
    assert_eq!(tracked("Alpha 12"), "Alpha 12");
    assert_eq!(tracked("中文標題"), "中\u{200a}文\u{200a}標\u{200a}題");
    assert_eq!(tracked("中文A測試2"), "中\u{200a}文A測\u{200a}試2");
    assert_eq!(tracked_latin("ALPHA 12"), "A\u{200a}L\u{200a}P\u{200a}H\u{200a}A 1\u{200a}2", "Latin headings take wide tracking");
    assert_eq!(tracked_latin("中文A測試"), "中\u{200a}文A測\u{200a}試", "mixed text tracks only within a script");
    assert_eq!(title_family("Alpha"), "Constantia");
    assert_eq!(title_family("中文"), "Microsoft JhengHei");
    assert_eq!(title_family("Alpha 中"), "Microsoft JhengHei");
}

#[test]
fn title_and_label_styles_follow_typography_contract() {
    for (text, bold) in [("Alpha", false), ("中文", true), ("Alpha 中", true)] {
        let style = title_style(text);
        assert_eq!(style.family, title_family(text));
        assert_eq!(style.bold, bold);
        assert!((20.0..=24.0).contains(&style.size));
        assert_eq!(style.fallback, TITLE_FALLBACK);
    }
}

#[test]
fn underline_is_empty_at_rest_and_has_an_arc_when_lit() {
    let bounds = Box2 {
        x: 10.0,
        y: 20.0,
        w: 100.0,
        h: 8.0,
    };
    assert!(underline_points(bounds, 0.0).is_empty());
    assert!(underline_points(bounds, -1.0).is_empty());
    for lit in [0.5, 1.0] {
        let points = underline_points(bounds, lit);
        assert!(points.len() > 2);
        assert_ne!(points.first(), points.last());
        assert!(points.iter().all(|p| {
            let (x, y) = (f32::from(p.x), f32::from(p.y));
            (bounds.x..=bounds.x + bounds.w).contains(&x)
                && (bounds.y..=bounds.y + bounds.h).contains(&y)
        }));
    }
}

#[test]
fn progress_ring_arc_is_more_visible_than_track() {
    for t in super::super::theme::both() {
        let sweep = 0.5;
        let arcs = ring_arcs(&t, sweep);
        assert_eq!(arcs.len(), 2);
        let (track, gold) = (arcs[0], arcs[1]);
        assert_eq!((track.0, track.1), (0.0, 360.0));
        assert_eq!((gold.0, gold.1), (-90.0, -90.0 + 360.0 * sweep));
        assert_eq!(track.3, t.orbit.opacity(RING_TRACK_ALPHA));
        assert_eq!(gold.3, t.gold.opacity(RING_ARC_ALPHA));
        let gold_is_wider = |arcs: &[(f32, f32, f32, Hsla)]| arcs[1].2 > arcs[0].2;
        assert!(gold_is_wider(&arcs));
        assert!(gold.3.a > track.3.a);
        let mut swapped = arcs.clone();
        swapped[0].2 = gold.2;
        swapped[1].2 = track.2;
        assert!(!gold_is_wider(&swapped));
        assert_eq!(ring_arcs(&t, 0.0), vec![track]);
    }
}

#[test]
fn progress_arcs_are_static_fractions() {
    for t in super::super::theme::both() {
        for (verified, total) in [(0, 7), (3, 7), (7, 7)] {
            let draw = || ring_arcs(&t, ring_sweep(verified, total).unwrap());
            let first = draw();
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert_eq!(first, draw());
            assert_eq!((first[0].0, first[0].1), (0.0, 360.0));
            if verified == 0 {
                assert_eq!(first.len(), 1);
            } else {
                assert_eq!(
                    (first[1].0, first[1].1),
                    (-90.0, -90.0 + 360.0 * ring_sweep(verified, total).unwrap())
                );
            }
        }
    }
}

#[test]
fn progress_ring_and_gold_effects_follow_contract() {
    for t in super::super::theme::both() {
        assert!(progress_ring(&t, 0, 0, 20.0).is_none());
        assert!(progress_ring(&t, 1, 2, 20.0).is_some());
        let off = gold_glow(&t, 0.0);
        let full = gold_glow(&t, 1.0);
        assert!(!off.is_empty());
        assert!(off.iter().all(|shadow| shadow.color.a == 0.0));
        assert!(full
            .iter()
            .any(|shadow| shadow.color.a > 0.0 && shadow.blur_radius > px(0.0)));
        assert_eq!(gold_glow(&t, 2.0), full);
        let stops = gold_fill_stops(&t);
        assert_eq!((stops[0].percentage, stops[1].percentage), (0.0, 1.0));
        assert_ne!(stops[0].color, stops[1].color);
        assert_eq!(gold_fill(&t), linear_gradient(180.0, stops[0], stops[1]));
    }
}

#[test]
fn progress_sweep_handles_empty_zero_and_overfull() {
    assert_eq!(ring_sweep(0, 7), Some(0.0));
    assert_eq!(ring_sweep(3, 6), Some(0.5));
    assert_eq!(ring_sweep(7, 7), Some(1.0));
    assert_eq!(ring_sweep(8, 7), Some(1.0));
    assert_eq!(ring_sweep(0, 0), None);
}

#[test]
fn emblem_geometry_is_bounded_and_distinct() {
    let kinds = [
        Emblem::Hourglass,
        Emblem::Scroll,
        Emblem::StarBook,
        Emblem::Astrolabe,
        Emblem::Armillary,
        Emblem::ResearchLens,
    ];
    let shapes: Vec<_> = kinds
        .into_iter()
        .map(|kind| emblem_strokes(kind, 80.0))
        .collect();
    for (i, shape) in shapes.iter().enumerate() {
        assert!(!shape.is_empty());
        assert!(shape.iter().all(|line| line.len() >= 2
            && line
                .iter()
                .all(|&(x, y)| (0.0..=80.0).contains(&x) && (0.0..=80.0).contains(&y))));
        for other in &shapes[..i] {
            assert_ne!(shape, other);
        }
    }
}

#[test]
fn the_portrait_is_the_256px_png_inside_the_window_icon() {
    let png = ico_png(ICON).expect("assets/chronos.ico must hold a PNG image");
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let side = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    assert_eq!((side(16), side(20)), (256, 256), "IHDR width and height");
    assert!(Assets
        .load(PORTRAIT)
        .unwrap()
        .is_some_and(|data| data.len() == png.len()));
}

#[test]
fn a_broken_icon_is_reported_not_drawn_blank() {
    assert_eq!(ico_png(&[]), None);
    assert_eq!(ico_png(b"not an icon at all"), None);
    // A directory that points past the end of the file.
    let mut ico = vec![0, 0, 1, 0, 1, 0];
    ico.extend([0, 0, 0, 0, 1, 0, 32, 0]);
    ico.extend(1000u32.to_le_bytes());
    ico.extend(22u32.to_le_bytes());
    assert_eq!(ico_png(&ico), None);
}

#[test]
fn kit_icons_still_load_through_the_app_assets() {
    assert!(Assets.load("icons/check.svg").unwrap().is_some());
    assert!(Assets
        .list("chronos/")
        .unwrap()
        .iter()
        .any(|name| name == PORTRAIT));
}

#[test]
fn the_frame_insets_its_second_hairline_three_pixels_and_studs_its_corners() {
    let outer = Box2 {
        x: 10.0,
        y: 20.0,
        w: 200.0,
        h: 80.0,
    };
    let g = frame_geometry(outer);
    assert_eq!(
        g.inner,
        Some(Box2 {
            x: 13.0,
            y: 23.0,
            w: 194.0,
            h: 74.0
        })
    );
    let k = f32::from(crate::desktop::theme::RADIUS_CARD) * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
    assert_eq!(
        g.studs,
        [(10.5 + k, 20.5 + k), (209.5 - k, 20.5 + k), (209.5 - k, 99.5 - k), (10.5 + k, 99.5 - k)]
    );
    assert_eq!(
        frame_geometry(Box2 {
            x: 0.0,
            y: 0.0,
            w: 6.0,
            h: 40.0
        })
        .inner,
        None
    );
}

#[test]
fn the_divider_is_a_two_row_checkerboard_of_whole_cells() {
    let g = checker_geometry(300.0, DIVIDER_H, 16.0);
    let columns = ((300.0 - 32.0) / CHECKER_CELL).floor() as usize;
    assert_eq!(g.cells.len(), columns, "half of the cells of two rows are painted");
    let rows: std::collections::BTreeSet<i32> = g.cells.iter().map(|c| c.1 as i32).collect();
    assert_eq!(rows.len(), 2, "two rows");
    for &(x, y, side) in &g.cells {
        assert_eq!(side, CHECKER_CELL);
        assert!(x >= 16.0 && x + side <= 284.0 && y >= 0.0 && y + side <= DIVIDER_H, "cell inside the margins");
        let (column, row) = (((x - g.cells[0].0) / side).round() as i32, ((y - g.cells[0].1) / side).round() as i32);
        assert_eq!((column + row) % 2, 0, "cells alternate like a checkerboard");
    }
    let top: Vec<f32> = g.cells.iter().filter(|c| c.1 == g.cells[0].1).map(|c| c.0).collect();
    let bottom: Vec<f32> = g.cells.iter().filter(|c| c.1 != g.cells[0].1).map(|c| c.0).collect();
    assert!(top.iter().all(|x| !bottom.contains(x)), "the rows are offset by one cell");
    assert!(checker_geometry(6.0, DIVIDER_H, 0.0).cells.is_empty(), "no room, no cells");
    assert!(checker_geometry(f32::NAN, DIVIDER_H, 0.0).cells.is_empty());
}

#[test]
fn the_divider_ink_is_structure_not_text() {
    for t in crate::desktop::theme::both() {
        let ink = checker_ink(&t);
        assert_ne!(ink, t.gold, "gold is kept for the stamp");
        assert_ne!(ink, t.text);
    }
}

#[test]
fn motion_breathes_slowly_and_rests_at_zero() {
    assert!((1.5..=3.0).contains(&BREATH_SECONDS));
    assert_eq!(breath(0.0), 0.0);
    for t in [0.3, 1.1, 2.0, 7.7] {
        assert!((breath(t) - breath(t + BREATH_SECONDS)).abs() < 1e-4);
        assert!((0.0..=1.0).contains(&breath(t)));
    }
    assert!((breath(BREATH_SECONDS / 2.0) - 1.0).abs() < 1e-5);
}

#[test]
fn the_star_field_is_sparse_faint_and_fixed() {
    let small = star_field(600.0, 400.0);
    let large = star_field(1200.0, 900.0);
    assert!(!small.is_empty());
    assert!(small
        .iter()
        .all(|s| s.alpha < 0.06 && s.alpha > 0.0 && s.x < 600.0 && s.y < 400.0));
    // Growing the panel keeps every star where it was.
    for star in &small {
        assert!(large.contains(star), "{star:?} moved when the panel grew");
    }
    assert_eq!(star_field(1200.0, 900.0), large);
    let per_megapixel = large.len() as f32 / (1200.0 * 900.0) * 1_000_000.0;
    assert!(
        (40.0..=140.0).contains(&per_megapixel),
        "{per_megapixel} stars per megapixel"
    );
    assert!(star_field(0.0, 500.0).is_empty());
}
