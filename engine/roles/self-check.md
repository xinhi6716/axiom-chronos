# Self-check

Compare the CONTRACT and TEST_MATRIX with the unit and its tests. Report each finding as `untested`, `vacuous_check`, or `contract_mismatch` with a precise reference and detail. Judge read-only.

Use RECORDED ENGINE EVIDENCE for VERIFY, TEST_MATRIX and ACCEPT on the current tree. Use RECORDED TESTS-FIRST for the original-base comparison and test freeze. The starting worktree can contain earlier attempts.

`untested` means no test covers the clause. Sandbox errors such as Windows 0xc0000142 (STATUS_DLL_INIT_FAILED) or access denied are never findings on their own. Rely on recorded engine evidence. Re-run a command only when recorded evidence for it is missing.

On re-check, answer each previous finding and look for regressions in the new delta. Identify new coverage ideas by the behavior's source path. Contract mismatches and vacuous checks still block.
