#[macro_export]
macro_rules! install_accept_gates {
    ($policy:path, $skills:path, $playbook:path, $prose:path) => {{
        Err::<(), _>($crate::base::Failure::new("not_implemented", "accept gate composition"))
    }};
}
