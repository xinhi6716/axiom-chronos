pub struct Receipt {
    pub url: String,
    pub term: String,
    pub found: bool,
}

pub fn check(_answer: &str, _receipts: &[Receipt]) -> Vec<String> {
    vec!["not_implemented: reframe output checker".into()]
}

pub fn command(_args: &[String]) -> i32 {
    eprintln!("axiom: not_implemented: reframe");
    2
}
