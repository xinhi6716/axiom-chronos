use std::sync::OnceLock;

pub fn compose() {
    static COMPOSED: OnceLock<()> = OnceLock::new();
    COMPOSED.get_or_init(|| {
        crate::seams::install_repo_ops(Box::new(crate::evolve::repo::LayaRepoOps)).expect("compose RepoOps");
    });
}
