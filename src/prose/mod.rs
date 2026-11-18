pub enum Profile {
    En,
    ZhTw,
    Owner,
    Docs,
    PrBody,
    Epistemics,
}

pub struct Hit {
    pub rule: String,
    pub line: usize,
    pub excerpt: String,
}

pub fn lint(text: &str, p: Profile) -> Vec<Hit> {
    let _ = (text, p);
    vec![]
}

pub fn against_digest(text: &str, digest: &str) -> Vec<Hit> {
    let _ = (text, digest);
    vec![]
}

pub fn command(args: &[String]) -> i32 {
    for pair in args.windows(2) {
        if pair[0] == "--profile"
            && !matches!(
                pair[1].as_str(),
                "en" | "zh-tw" | "owner" | "docs" | "pr-body" | "epistemics"
            )
        {
            eprintln!("axiom: lint --prose: unknown profile {}", pair[1]);
            return 2;
        }
    }
    eprintln!("axiom: not_implemented: lint --prose");
    2
}
