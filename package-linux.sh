#!/bin/sh
# Build the Linux download: dist/cullreel-VERSION-linux-ARCH.tar.gz and its checksum.
set -eu
cd "$(dirname "$0")"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' rust/Cargo.toml | head -n 1)
name="cullreel-$version-linux-$(uname -m)"
# Keep the builder's own directories out of the program.
RUSTFLAGS="--remap-path-prefix=$PWD=/build --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo" \
    cargo build --release --locked --manifest-path rust/Cargo.toml
rm -rf "dist/$name"
mkdir -p "dist/$name"
install -m755 rust/target/release/cullreel "dist/$name/"
install -m644 LICENSE THIRD-PARTY-LICENSES.txt "dist/$name/"
"dist/$name/cullreel" --version
tar -C dist --owner=0 --group=0 --numeric-owner -czf "dist/$name.tar.gz" "$name"
rm -rf "dist/$name"
(cd dist && sha256sum "$name.tar.gz" | tee SHA256SUMS)
