# Long batch

A batch that calls Codex sizes its worker pool from `AXIOM_CODEX_MAX_PARALLEL`, minus the slots the wish itself still needs, and never hard-codes a smaller pool.

Have a fresh `chronos:dispatcher` run one pilot unit before any fan-out. Only after a clean pilot may the supervisor launch the full batch. If the launcher is unavailable, report the verified pilot and blocked launch. Close the goal as `waiting` once the supervisor reports its live `pid` and fresh absolute `progress_file` and `marker_file` paths. `$!` in Git Bash is not a Windows pid. The batch writes progress and publishes the marker only on success. No model runs while the goal waits. A headless `axiom wish` waits by itself. In other sessions, give the user `axiom wait <session>`. Axiom resumes on the marker or process exit. A batch that died without its marker is a failure; diagnose it before continuing. Never watch a batch.

Launch long batches and large unpacks through `axiom launch --kind <kind> [--need <size>] [--session <session>] [--progress <file>] [--marker <file>] [--register <dir>=<class>] -- <argv...>`. Use `batch` or `unpack` for `<kind>`. It starts the command detached and reports its pid; exit 75 means paused for disk space. Free space, then resume.
