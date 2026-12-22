#!/usr/bin/env bash
# Builds the demo page into dist/demo/. Any static file server can serve it.
#
#   tools/build_demo.sh [directory with .ksm models, default: models]
#
# Needs the wasm32-unknown-unknown target and wasm-bindgen; uses wasm-opt if
# it is there. Both are looked up in $PATH and in build/tools/.
set -euo pipefail
cd "$(dirname "$0")/.."

models=${1:-models}
PATH="$PWD/build/tools/wb/bin:$PWD/build/tools/node_modules/.bin:$PATH"

want=$(sed -n 's/^wasm-bindgen = "=\(.*\)"$/\1/p' crates/keystroke-wasm/Cargo.toml)
have=$(wasm-bindgen --version 2>/dev/null | cut -d' ' -f2 || true)
if [ "$have" != "$want" ]; then
    echo "wasm-bindgen $want is needed (found: ${have:-none}). Install it with:" >&2
    echo "  cargo install wasm-bindgen-cli --version $want --locked --root build/tools/wb" >&2
    exit 1
fi
if ! compgen -G "$models/*.ksm" >/dev/null; then
    echo "no .ksm models in $models/" >&2
    exit 1
fi

# Error messages in the engine name source files: leave out where this machine keeps them.
CARGO_ENCODED_RUSTFLAGS=$(printf '%s\x1f%s' \
    "--remap-path-prefix=$HOME=~" "--remap-path-prefix=$PWD=keystroke")
export CARGO_ENCODED_RUSTFLAGS
cargo build --release --target wasm32-unknown-unknown -p keystroke-wasm

rm -rf dist/demo
mkdir -p dist/demo/engine dist/demo/data/layouts dist/demo/models
cp -R demo/. dist/demo/
cp data/geometry.json dist/demo/data/
cp data/layouts/*.json data/layouts/LICENSE* dist/demo/data/layouts/
cp LICENSE dist/demo/
cp "$models"/*.ksm dist/demo/models/
python3 tools/list_models.py "$models" --out dist/demo/models/index.json

wasm-bindgen --target web --no-typescript --out-dir dist/demo/engine \
    "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/keystroke_wasm.wasm"
wasm=dist/demo/engine/keystroke_wasm_bg.wasm
if command -v wasm-opt >/dev/null; then
    # Only what rustc uses by default, which every current browser has.
    wasm-opt -O3 --enable-bulk-memory --enable-nontrapping-float-to-int \
        --enable-sign-ext --enable-mutable-globals --enable-reference-types \
        --enable-multivalue "$wasm" -o "$wasm.opt"
    mv "$wasm.opt" "$wasm"
fi
echo "dist/demo: engine $(($(wc -c <"$wasm") / 1024)) KB, $(gzip -c "$wasm" | wc -c | awk '{print int($1 / 1024)}') KB compressed"
