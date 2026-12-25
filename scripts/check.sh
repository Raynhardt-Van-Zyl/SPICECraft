#!/usr/bin/env bash
# Run the repository checks on this machine.
#
#   scripts/check.sh              formatting, lints, tests, examples and studies
#   scripts/check.sh --reference  comparison with ngspice 44.2 (see NGSPICE.md)
#
# CARGO_TARGET_DIR selects the build folder. Use one folder per checkout.
# NGSPICE selects the ngspice program for --reference.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

export CARGO_PROFILE_TEST_DEBUG="${CARGO_PROFILE_TEST_DEBUG:-0}"
output="$(mktemp -d)"
trap 'rm -rf "$output"' EXIT
binary="${CARGO_TARGET_DIR:-target}/debug/spicecraft"

run() {
    printf '\n== %s\n' "$*"
    "$@"
}

reference() {
    local ngspice="${NGSPICE:-ngspice}" log="$output/reference.log" version
    version="$("$ngspice" --version 2>&1)" || {
        echo "Cannot run '$ngspice'. Set NGSPICE to the ngspice 44.2 program." >&2
        exit 1
    }
    if ! grep -Eq 'ngspice-44\.2([^0-9]|$)' <<<"$version"; then
        echo "'$ngspice' is not ngspice 44.2. Other versions can give other values." >&2
        exit 1
    fi
    if ! cargo test --locked -p spice-core --test ngspice_reference -- \
        --ignored --nocapture --test-threads=1 >"$log" 2>&1; then
        # A failure can follow thousands of successful comparisons.
        # Show its assertion and the values before it.
        grep -E -B 5 -A 8 'panicked at|^error(\[|:)' "$log" || true
        tail -n 30 "$log"
        trap - EXIT
        echo "The complete log is in $log" >&2
        exit 1
    fi
    python3 scripts/reference_counts.py "$log"
    run cargo build --locked --bin spicecraft
    run python3 -B scripts/deck_check.py --binary "$binary" --ngspice "$ngspice"
    # One deck needs 200,000 time steps, which takes too long without optimization.
    run cargo build --locked --release --bin spicecraft
    run python3 -B scripts/external_check.py --ngspice "$ngspice" \
        --binary "${CARGO_TARGET_DIR:-target}/release/spicecraft"
}

kernel() {
    local workers
    run cargo fmt --all -- --check
    run cargo clippy --locked --workspace --all-targets -- -D warnings
    run cargo check --locked -p spice-core --features parallel-faer
    run cargo test --locked --workspace --all-targets
    run cargo test --locked --workspace --doc
    run env RUSTDOCFLAGS='-D warnings' cargo doc --locked --no-deps --workspace

    run python3 -B scripts/check_examples.py "$binary"
    run python3 -B -m unittest discover -s scripts
    run python3 -B scripts/deck_check.py --binary "$binary" --damaged
    run python3 -B benchmarks/sweeps.py --smoke "$binary"
    run python3 -B benchmarks/temperature.py --smoke "$binary"
    run python3 -B benchmarks/switch_events.py --binary "$binary"
    run python3 -B benchmarks/switch_poles.py --binary "$binary"
    run cargo run --locked --quiet -p spice-core --example monte_carlo_bench -- --smoke

    run python3 -B -m unittest discover -s workflows/divider_yield
    run python3 -B -m unittest discover -s workflows/winding_study
    run python3 -B -m unittest discover -s workflows/rc_lowpass
    # One and four workers must give the same files.
    for workers in 1 4; do
        printf '\n== divider and filter studies with %s worker(s)\n' "$workers"
        python3 -B workflows/divider_yield/divider_yield.py --binary "$binary" \
            --workers "$workers" >"$output/yield-$workers.txt"
        python3 -B workflows/rc_lowpass/rc_lowpass.py --binary "$binary" \
            --workers "$workers" --svg "$output/rc-$workers.svg"
    done
    run cmp "$output/yield-1.txt" "$output/yield-4.txt"
    run cmp "$output/rc-1.svg" "$output/rc-4.svg"
    run python3 -B workflows/winding_study/winding_study.py --binary "$binary"
    run python3 -B workflows/winding_study/winding_study.py --binary "$binary" --reverse
    run python3 -B workflows/winding_study/winding_study.py --binary "$binary" --sweep-minimum

    # Solvers that are off by default.
    run cargo test --locked -p spice-core --features experimental-ac-scalar --lib \
        --test compiled_ac --test compiled_fet_ac --test compiled_diode_ac \
        --test compiled_bjt_ac --test compiled_controlled_ac --test compiled_behavioral_ac
    run python3 -B -m unittest discover -s benchmarks -p test_ac_compare.py
    run cargo test --locked -p spice-core --features experimental-dc-batch \
        --test integration_dc_source_reuse
}

commit="$(git rev-parse --short HEAD)" || {
    echo "Git cannot read this checkout. On Windows, use a clone made inside WSL." >&2
    exit 1
}
changes="$(git status --porcelain)"

case "$#:${1:-}" in
    0:) kernel ;;
    1:--reference) reference ;;
    *)
        echo "Usage: scripts/check.sh [--reference]" >&2
        exit 2
        ;;
esac
printf '\nAll checks passed at commit %s%s\n' "$commit" "${changes:+ with uncommitted changes}"
