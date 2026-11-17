//! AFTER orch-core + release deps: run T11 with two begins, a finish and a reader
//! in one loom schedule. Instrument the real store-release boundary to compare
//! the local map and disk, and reject a lost insert. The negative control must
//! fail that assertion. A mirrored mutex/map is not evidence about the real leaf.

#[test]
fn loom_real_claims_leaf_t11() {
    panic!("BLOCKED AFTER orch-core: real claims-leaf seam and release-owned loom dependency pins required for T11");
}
