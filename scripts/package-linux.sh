#!/usr/bin/env bash
# Linux release packages (PLAN.md Phase 10): the .deb and the .rpm, from
# packaging/linux/nfpm.yaml.
#   scripts/package-linux.sh [--version 0.1.0] [--no-build]
# Writes dist/openperiph_<version>_amd64.deb and
# dist/openperiph-<version>-1.x86_64.rpm. Needs nfpm on PATH
# (https://nfpm.goreleaser.com; CI downloads a pinned release).
#
# --version defaults to the workspace version in Cargo.toml. A pre-release
# (0.1.0-rc.1, 0.1.0-dev.42) sorts before the release in both formats.
# --no-build packages target/release as it is (CI builds first).
set -euo pipefail

cd "$(dirname "$0")/.."

version=""
build=1
while [ $# -gt 0 ]; do
    case "$1" in
        --version) version="$2"; shift 2 ;;
        --no-build) build=0; shift ;;
        *) echo "usage: $0 [--version X.Y.Z] [--no-build]" >&2; exit 2 ;;
    esac
done

if [ -z "$version" ]; then
    version=$(awk '/^\[workspace\.package\]/{p=1; next} /^\[/{p=0} p && /^version *=/{gsub(/[" ]/, "", $0); sub(/version=/, ""); print; exit}' Cargo.toml)
fi
[ -n "$version" ] || { echo "no version" >&2; exit 1; }

case "$(uname -m)" in
    x86_64) arch=amd64 ;;
    aarch64) arch=arm64 ;;
    *) echo "unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac

if [ "$build" = 1 ]; then
    cargo build --release --locked -p openperiph-daemon -p openperiph-ui -p openperiph-cli
fi
for b in openperiphd openperiph-ui openperiph; do
    [ -x "target/release/$b" ] || { echo "target/release/$b is missing" >&2; exit 1; }
done

mkdir -p dist
export VERSION="$version" ARCH="$arch"
for format in deb rpm; do
    nfpm package --config packaging/linux/nfpm.yaml --packager "$format" --target dist/
done
ls -l dist/*.deb dist/*.rpm
