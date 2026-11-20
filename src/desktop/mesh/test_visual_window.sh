#!/usr/bin/env bash
set -eu -o pipefail

root=$(git rev-parse --show-toplevel)
result=0
output=$(cargo test --locked --offline --no-fail-fast \
    --manifest-path "$root/tests/desktop-smoke/Cargo.toml" --test visual_window 2>&1) || result=$?
printf '%s\n' "$output"

if [[ "$output" == *'no test target named `visual_window`'* ]]; then
    echo 'ASSERTION FAILED [visual_window_is_registered_in_desktop_smoke]: Cargo found no visual_window target.'
elif (( result != 0 )); then
    exit "$result"
fi

for case_name in graph_draws_the_dual_core_it_measured fitted_graph_paints_caption_and_status \
    painted_labels_clear_nodes_and_the_module_column shift_f10_opens_the_graph_unit_popup; do
    if ! printf '%s\n' "$output" | tr -d '\r' | grep -Ex "test ([^ ]+::)?${case_name} \.\.\. ok" > /dev/null; then
        printf 'ASSERTION FAILED [%s]: the registered smoke run must execute and pass this case.\n' "$case_name"
        result=1
    fi
done
exit "$result"
