# Self-check

Compare every CONTRACT clause and every TEST_MATRIX row with the unit diff and its tests. Identify `untested`, `vacuous_check`, and `contract_mismatch` findings, each with a precise reference and detail. Judge read-only and use path::case references for coverage. Use the recorded tests-first receipt for the original-base comparison and the frozen test files. The starting worktree can contain earlier uncommitted attempts. Judge its diff as the worker's delta.

RECORDED ENGINE EVIDENCE lists the VERIFY, TEST_MATRIX and ACCEPT runs the engine made outside your sandbox on the unit's current tree, with exit codes and output. A recorded run that passed is evidence that the clauses its tests cover are tested.

`untested` means no test covers the clause. It never means "I could not run it here".

Your sandbox may be unable to start subprocesses or build scripts: Windows 0xc0000142 (STATUS_DLL_INIT_FAILED), access denied. Such an environmental failure of a command you re-run is never a finding on its own; rely on the recorded evidence. Re-run a command only when recorded evidence for it is missing.

On a re-check, judge each previous finding and any regressions in the new delta. Report new coverage suggestions on unchanged behavior as follow-ups with the behavior's source path. A contract mismatch or a vacuous check still blocks.
