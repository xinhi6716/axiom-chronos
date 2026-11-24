// No console window when started from the desktop. Given a command, it behaves as the `axiom` CLI,
// so one program can serve as its own bridge and hooks.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    compose();
    let desktop = args.is_empty() || args[0].starts_with("--");
    if !desktop {
        std::process::exit(axiom::cli::main(std::env::args_os().collect()));
    }
    match axiom::desktop::parse_options(&args) {
        Ok(options) => std::process::exit(axiom::desktop::run(options)),
        Err(message) => {
            eprintln!("chronos: {message}");
            std::process::exit(2);
        }
    }
}

fn compose() {
    axiom::install_arena_records().expect("install the arena record reader");
    axiom::compose_graph();
    axiom::compose_routines();
}

#[cfg(test)]
mod tests {
    #[test]
    fn desktop_composition_installs_the_arena_reader() {
        let store = tempfile::tempdir().unwrap();
        super::compose();
        let active = axiom::seams::arena_record::active(store.path(), axiom::base::arena::MAP_SUBJECT);
        assert!(
            active.is_ok_and(|record| record.is_none()),
            "a fresh desktop store must be readable through the arena seam"
        );
    }
}
