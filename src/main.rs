fn main() {
    axiom::playbook::install_narrator_prose_check(axiom::cli::compose::narrator_prose_passes);
    std::process::exit(axiom::cli::main(std::env::args_os().collect()))
}
