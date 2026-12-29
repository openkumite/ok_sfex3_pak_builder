#!/bin/sh
# `sh fuzz/run.sh [SECONDS] [TARGET...]`: fuzzes every target (60 seconds each by default, all at once), then runs vector
# programs translated and not translated against each other. Fails if anything was found: fuzz/artifacts/.
# The targets are built for 32 bits, as a pak is: a sum that is too large there is not on 64. (On Linux that needs
# g++-multilib and `rustup target add i686-unknown-linux-gnu`; TARGET names another one.) Stable Rust does; `cargo fuzz`
# works, too.
set -eu
cd "$(dirname "$0")"
secs=${1:-60}
[ $# -gt 0 ] && shift
targets=${*:-card picture program sound transfer vector}
target=${TARGET:-i686-unknown-linux-gnu}
bins=""
for t in $targets; do
    [ "$t" = vector ] || bins="$bins --bin $t"
done
if [ -n "$bins" ]; then
    # (what cargo-fuzz has the compiler do; the parts that are only for fuzzing are behind the first)
    flags="--cfg fuzzing -Cpasses=sancov-module -Cllvm-args=-sanitizer-coverage-level=4"
    flags="$flags -Cllvm-args=-sanitizer-coverage-inline-8bit-counters -Cllvm-args=-sanitizer-coverage-pc-table"
    flags="$flags -Cllvm-args=-sanitizer-coverage-trace-compares -Ccodegen-units=1"
    # shellcheck disable=SC2086
    RUSTFLAGS="$flags" cargo build --locked --release --target "$target" $bins
fi
mkdir -p artifacts
running=""
for t in $targets; do
    [ "$t" = vector ] && continue
    mkdir -p "corpus/$t" "artifacts/$t"
    "target/$target/release/$t" -max_total_time="$secs" -timeout=20 -rss_limit_mb=2048 -len_control=0 -max_len=16384 \
        -artifact_prefix="artifacts/$t/" "corpus/$t" > "artifacts/$t.log" 2>&1 &
    running="$running $t:$!"
done
failed=""
for r in $running; do
    wait "${r#*:}" || failed="$failed ${r%:*}"
    echo "== ${r%:*}"
    grep -E "^Done|panicked at|ERROR|SUMMARY|Test unit written" -A1 "artifacts/${r%:*}.log" || true
done
case " $targets " in *" vector "*)
    echo "== vector"
    (
        cd vector
        rustup target add wasm32-wasip1 > /dev/null 2>&1 || true
        RUSTFLAGS="--cfg fuzzing -Ctarget-feature=+simd128" cargo build --locked --profile guest --target wasm32-wasip1 -p guest
        RUSTFLAGS="--cfg fuzzing" cargo run --locked --release -- target/wasm32-wasip1/guest/guest.wasm "$secs"
    ) || failed="$failed vector"
esac
if [ -n "$failed" ]; then
    echo "!! found something:$failed"
    exit 1
fi
