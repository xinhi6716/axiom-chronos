use crate::{perf_support::results, release_support::Matrix};

pub type Scenario<'a> = (&'static str, &'a str, &'a str);

pub fn view_plan(matrix: &Matrix) -> Vec<Scenario<'_>> {
    results::required_gates(matrix)
        .into_iter()
        .filter(|(_, view)| *view != "*")
        .map(|(gate, view)| {
            let scenario = match (gate, view) {
                ("frame", "run") => "animation",
                ("frame", "wishes") => "scrolling",
                _ => view,
            };
            (gate, view, scenario)
        })
        .collect()
}
