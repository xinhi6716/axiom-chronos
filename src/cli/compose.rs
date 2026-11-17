use std::sync::OnceLock;

pub fn compose() {
    static COMPOSED: OnceLock<()> = OnceLock::new();
    COMPOSED.get_or_init(|| {
        crate::seams::install_graph_tx(Box::new(crate::graph::store::GraphTxAdapter)).expect("install graph transaction adapter");
    });
}
