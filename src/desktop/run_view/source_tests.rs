#[cfg(test)]
pub(super) fn production_source() -> String {
    [
        include_str!("../run_view.rs"), include_str!("details.rs"), include_str!("cards.rs"),
        include_str!("columns.rs"), include_str!("banner.rs"), include_str!("activity.rs"), include_str!("notices.rs"),
        include_str!("board.rs"), include_str!("text.rs"), include_str!("stages.rs"),
    ]
    .iter()
    .map(|s| s.split_once("#[cfg(test)]").map_or(*s, |(prod, _)| prod))
    .collect::<Vec<_>>()
    .join("
")
}
