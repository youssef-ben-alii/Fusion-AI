#!/bin/sh
# Every automated test of the engine. The two groups run at the same time.
cd "$(dirname "$0")" || exit 1
cargo test -q -p fusion-engine --no-run || exit 1
cargo test -q -p fusion-engine --test small 2>&1 & a=$!
cargo test -q -p fusion-engine --test pipeline -- --test-threads=8 2>&1; b=$?
wait $a && exit $b
