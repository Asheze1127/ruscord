#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p target/coverage
export RUSTFLAGS="-C instrument-coverage"
# Keep previous builds out of the object set, even after a feature or code change.
export CARGO_TARGET_DIR=$(mktemp -d "$PWD/target/coverage/run.XXXXXX")
export LLVM_PROFILE_FILE="$CARGO_TARGET_DIR/%p-%m.profraw"
cargo test --locked --workspace
xcrun llvm-profdata merge -sparse "$CARGO_TARGET_DIR"/*.profraw -o "$CARGO_TARGET_DIR/test.profdata"
objects=()
for f in "$CARGO_TARGET_DIR"/debug/deps/*; do
    if [[ -x "$f" && ! "$f" =~ \.dylib$ && -f "$f" ]]; then objects+=(-object "$f"); fi
done
xcrun llvm-cov report --instr-profile="$CARGO_TARGET_DIR/test.profdata" "${objects[@]}" \
    -ignore-filename-regex='(/tests/|tests\.rs|/\.cargo/|rustc/.*/library/)' | tee target/coverage/report.txt
