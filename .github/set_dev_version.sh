#!/usr/bin/env bash
# Makes this checkout version X.Y.Z-dev.N, for a trial release. Usage: set_dev_version.sh N
set -euo pipefail

sed "s/^version = \"\(.*\)\"/version = \"\1-dev.$1\"/" Cargo.toml > Cargo.toml.new
mv Cargo.toml.new Cargo.toml
cargo update --workspace
