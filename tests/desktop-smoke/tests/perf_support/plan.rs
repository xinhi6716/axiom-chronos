use crate::release_support::Matrix;

pub type Scenario<'a> = (&'static str, &'a str, &'a str);

pub fn view_plan(_matrix: &Matrix) -> Vec<Scenario<'_>> {
    vec![
        ("frame", "run", "animation"),
        ("frame", "wishes", "scrolling"),
        ("event_to_pixel", "run", "event_to_pixel"),
    ]
}
