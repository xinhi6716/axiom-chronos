use super::*;
use std::prelude::v1::test;
#[test]
fn caption_glyphs_have_distinct_bounded_vector_paths() {
    use Celestial::*;
    let glyphs = [
        Sun, Moon, Earth, Star, Jupiter, Saturn, Venus, Mercury, Gemini, Dot,
    ];
    let paths: Vec<_> = glyphs.iter().map(|g| celestial_paths(*g, 12.)).collect();
    for (i, path) in paths.iter().enumerate() {
        assert!(
            path.iter()
                .flatten()
                .all(|(x, y)| (0.5..=11.5).contains(x) && (0.5..=11.5).contains(y)),
            "{:?}",
            glyphs[i]
        );
        for other in &paths[..i] {
            assert_ne!(path, other);
        }
    }
}
