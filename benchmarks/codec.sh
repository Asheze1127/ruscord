#!/bin/sh
set -eu
cargo build --release --locked -p pico-audio --bin pico-loopback
for mode in 2 5 10 5-quiet 5-loss; do
    out="benchmarks/results/$1-$mode"
    test ! -e "$out"
    peers=${mode%-*}
    option=""
    case $mode in
        5-quiet) option="--silent" ;;
        5-loss) option="--loss-percent 3" ;;
    esac
    target/release/pico-loopback --peers "$peers" --seconds 70 $option > "$out.csv" &
    pid=$!
    python3 benchmarks/measure.py sample --app poc --scenario smoke --pid "$pid" \
        --warmup 2 --seconds 20 --trials 3 --out "$out"
    wait "$pid"
    mv "$out.csv" "$out/codec.csv"
done
