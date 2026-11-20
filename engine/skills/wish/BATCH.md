# Long batch

A batch that calls Codex sizes its worker pool from `AXIOM_CODEX_MAX_PARALLEL`, minus the slots the wish itself still needs, and never hard-codes a smaller pool.

Have one fresh `chronos:dispatcher` run the batch pilot as a foreground unit. Verify its output and fix what it reveals before handing the full batch to the supervisor. If the launcher is unavailable, report the verified pilot and the blocked launch. Once the supervised batch reports its live pid and fresh absolute `progress_file` and `marker_file` paths, close the goal as `waiting` with those fields and a note naming the batch. The batch writes progress and publishes the marker only on success. A headless `axiom wish` waits by itself. In other sessions, give the user `axiom wait <session>`. Axiom resumes on the marker or process exit. Diagnose an exit without the marker before continuing.

Launch long batches and large unpacks through `axiom launch --kind <kind> [--need <size>] [--session <session>] [--progress <file>] [--marker <file>] [--register <dir>=<class>] -- <argv...>`. Use `batch` or `unpack` for `<kind>`. It starts the command detached and reports its pid; exit 75 means paused for disk space. Free space, then resume.
