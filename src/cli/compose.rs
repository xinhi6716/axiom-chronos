use std::sync::OnceLock;

pub fn compose() {
    static COMPOSED: OnceLock<()> = OnceLock::new();
    COMPOSED.get_or_init(|| {
        crate::seams::install_conflict_oracle(Box::new(crate::graph::conflicts::GraphConflictOracle(crate::base::axiom_home()))).expect("install conflict oracle");
    });
}
