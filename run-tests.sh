#!/usr/bin/env bash
# Build once, then run independent test groups side by side.
# Usage: ./run-tests.sh [ai|core|re|dbg|presence|widgets|<file in tests/> ...]   (default: all)
# It leaves room for the rest of the computer: at most $GROUPS_AT_ONCE groups with $RUST_TEST_THREADS tests each,
# and a group that hangs is stopped after $GROUP_SECONDS.
# In brackets, so that the shell has read all of it before it starts and an edit meanwhile does no harm.
{
cd "$(dirname "$0")" || exit 1
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-12} RUST_TEST_THREADS=${RUST_TEST_THREADS:-4}
at_once=${GROUPS_AT_ONCE:-6} limit=${GROUP_SECONDS:-1500}
log=$(mktemp -d)
cargo test --no-run --message-format=short 2>"$log/build" || { grep -E "error|warning: unused" -A6 "$log/build" | head -80; exit 1; }
grep -E "^src.*warning|^warning" "$log/build" | head -20
bin() { sed -nE "s/.*Executable.*$1.*\((.*)\)/\1/p" "$log/build" | tr '\\' '/' | head -1; }
unit=$(bin "src.lib\.rs")
# Every file in tests/ is a group of its own, next to the unit test groups.
groups=("$@")
[ $# -eq 0 ] && groups=(ai core re dbg presence widgets $(basename -s .rs tests/*.rs))
# These measure time, so they run alone once the machine is quiet: group and test.
timed=("links quick_enough" "re crowded_strings_do_not_multiply_the_votes" "widgets scoring_a_large_symbol_table_is_quick" "derive cancelling" "debugger nothing_leaks" "logs a_hot_function_stays_fast" "logs many_hot_calls_stay_fast" "logs what_it_costs" "ui_debug large_programs_stay_quick" "ui_know half_a_million_symbols_stay_smooth" "ui_know learning_from_a_large_library_stays_smooth" "knowledge what_was_seen_is_put_together_quickly" "ui_find it_never_holds_up_a_frame" "ui_source long_lines_are_drawn_in_part")
# Runs one group and keeps how it ended.
group() { local g=$1; shift; timeout "$limit" "$@" >"$log/$g" 2>&1; echo $? >"$log/$g.exit"; }
for g in "${groups[@]}"; do
  while (( $(jobs -rp | wc -l) >= at_once )); do wait -n; done
  skip=()
  for t in "${timed[@]}"; do [ "${t%% *}" = "$g" ] && skip+=(--skip "${t#* }"); done
  case $g in
    ai) group "$g" "$unit" ai:: --skip ui:: "${skip[@]}" & ;;
    core) group "$g" "$unit" core:: "${skip[@]}" & ;;
    re) group "$g" "$unit" re:: --skip core:: "${skip[@]}" & ;;
    dbg) group "$g" "$unit" dbg:: "${skip[@]}" & ;;
    presence) group "$g" "$unit" presence:: --skip ui:: "${skip[@]}" & ;;
    widgets) group "$g" "$unit" ui:: "${skip[@]}" & ;;
    *) group "$g" "$(bin "tests.$g\.rs")" "${skip[@]}" & ;;
  esac
done
wait
failed=()
for g in "${groups[@]}"; do
  code=$(cat "$log/$g.exit")
  [ "$code" = 0 ] || failed+=("$g")
  [ "$code" = 124 ] && echo "== $g: stopped after $limit s, still running: $(grep -E 'has been running' "$log/$g" | head -3)"
  echo "== $g: $(grep -E '^test result' "$log/$g")"
  grep -E "FAILED|panicked|left:|right:|^error" -A2 "$log/$g" | head -40
done
for t in "${timed[@]}"; do
  read -r g name <<<"$t"
  [[ " ${groups[*]} " == *" $g "* ]] || continue
  case $g in ai|core|re|dbg|presence|widgets) exe=$unit ;; *) exe=$(bin "tests.$g\.rs") ;; esac
  timeout "$limit" "$exe" "$name" >"$log/timed" 2>&1 || failed+=("$name")
  echo "== timed $name: $(grep -E '^test result' "$log/timed" | tail -1)"
  grep -E "FAILED|panicked" -A2 "$log/timed" | head -20
done
rm -rf "$log"
# Said in words too, because a pipe behind this script hides its exit code.
[ ${#failed[@]} -eq 0 ] && echo "ALL PASSED" || { echo "FAILED: ${failed[*]}"; exit 1; }
exit
}
