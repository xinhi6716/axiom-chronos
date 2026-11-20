use std::{fs, path::Path};

pub(super) fn fixtures() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    include_str!("unslop.tsv").lines().map(|line| {
        let mut fields = line.split('\t');
        (
            fields.next().unwrap(),
            fields.next().unwrap(),
            fields.next().unwrap(),
        )
    })
}

pub(super) fn upstream_unslop(root: &Path) -> (&'static str, String) {
    let vendor = root.join("third_party/pstack");
    let manifest = root.join("engine/pstack-triggers.toml");
    if vendor.try_exists().expect("inspect vendor directory")
        || manifest
            .try_exists()
            .expect("inspect pstack-skills manifest")
    {
        let skill = vendor.join("skills/unslop/SKILL.md");
        let rules = fs::read_to_string(&skill).unwrap_or_else(|err| {
            panic!(
                "vendored unslop rules unreadable: {}: {err}",
                skill.display()
            )
        });
        ("vendored", rules)
    } else {
        (
            "snapshot",
            include_str!("unslop-0.15.42-headings.md").to_owned(),
        )
    }
}
