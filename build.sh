#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

MODE="build"
PROFILE="debug"
RUN_TESTS=false
DO_CLEAN=false

usage() {
    cat <<EOF
Usage: $(basename "$0") [options]

Rebuild the SimulacraRust workspace.

Options:
  -r, --release   Build in release mode (optimized)
  -t, --test      Run workspace tests after building
  -c, --check     Type-check only (cargo check --workspace)
      --clean     Run cargo clean before building
  -h, --help      Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        -r|--release)
            PROFILE="release"
            shift
            ;;
        -t|--test)
            RUN_TESTS=true
            shift
            ;;
        -c|--check)
            MODE="check"
            shift
            ;;
        --clean)
            DO_CLEAN=true
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "Error: unknown option '$1'" >&2
            usage >&2
            exit 1
            ;;
    esac
done

if ! command -v cargo >/dev/null 2>&1; then
    echo "Error: 'cargo' not found in PATH. Install Rust via https://rustup.rs" >&2
    exit 1
fi

CARGO_PROFILE_FLAG=()
if [[ "$PROFILE" == "release" ]]; then
    CARGO_PROFILE_FLAG+=(--release)
fi

if [[ "$DO_CLEAN" == true ]]; then
    echo "==> Cleaning workspace..."
    cargo clean
fi

if [[ "$MODE" == "check" ]]; then
    echo "==> Checking SimulacraRust workspace ($PROFILE)..."
    cargo check --workspace "${CARGO_PROFILE_FLAG[@]}"
else
    echo "==> Building SimulacraRust workspace ($PROFILE)..."
    cargo build --workspace "${CARGO_PROFILE_FLAG[@]}"
fi

if [[ "$RUN_TESTS" == true ]]; then
    echo "==> Running workspace tests ($PROFILE)..."
    cargo test --workspace "${CARGO_PROFILE_FLAG[@]}"
fi

if [[ "$MODE" == "build" ]]; then
    BIN_PATH="$ROOT_DIR/target/$PROFILE/simulacra-cli"
    echo "==> Done."
    if [[ -f "$BIN_PATH" ]]; then
        echo "    CLI binary: $BIN_PATH"
    fi
else
    echo "==> Done."
fi
