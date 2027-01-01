#!/bin/sh
# Run cullreel from anywhere:
#   cullreel [run] [folder] [--port N] [--no-open]
#   cullreel stop
set -e
SELF="$0"
while [ -L "$SELF" ]; do
    DIR="$(cd -P "$(dirname "$SELF")" && pwd)"
    TARGET="$(readlink "$SELF")"
    case "$TARGET" in
        /*) SELF="$TARGET" ;;
        *)  SELF="$DIR/$TARGET" ;;
    esac
done
ROOT="$(cd -P "$(dirname "$SELF")" && pwd)"
RUST_BIN="$ROOT/rust/target/release/cullreel"

case "${1:-}" in
    run)
        shift
        ;;
    stop)
        stopped=0
        if command -v pkill >/dev/null 2>&1; then
            if pkill -f "$RUST_BIN" 2>/dev/null; then
                stopped=1
            fi
        else
            pids=$(ps -ax -o pid= -o args= 2>/dev/null | awk -v bin="$RUST_BIN" 'index($0, bin) { print $1 }')
            if [ -n "$pids" ]; then
                # shellcheck disable=SC2086
                kill $pids 2>/dev/null && stopped=1
            fi
        fi
        if [ "$stopped" -eq 1 ]; then
            echo "cullreel stopped."
        else
            echo "cullreel is not running."
        fi
        exit 0
        ;;
esac

need_build=0
if [ ! -x "$RUST_BIN" ]; then
    need_build=1
elif [ -n "$(find "$ROOT/rust/src" "$ROOT/cullreel/web" "$ROOT/rust/Cargo.toml" "$ROOT/rust/Cargo.lock" -newer "$RUST_BIN" -print -quit 2>/dev/null)" ]; then
    need_build=1
fi
if [ "$need_build" -eq 1 ]; then
    echo "Building cullreel (Rust)..."
    cargo build --release --manifest-path "$ROOT/rust/Cargo.toml"
fi
CULLREEL_ROOT="$ROOT" exec "$RUST_BIN" "$@"
