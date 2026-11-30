#!/usr/bin/env bash
set -euo pipefail

repo=$(git -C "$(dirname -- "${BASH_SOURCE[0]}")" rev-parse --show-toplevel)
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT

# Use the current checkout, including edits, while excluding ignored files and local notes.
cd "$repo"
git ls-files -z --deduplicate --cached --others --exclude-standard -- \
    AGENTS.md LICENSE README.md Cargo.toml Cargo.lock .agents .cargo docs editors gui/qt \
    packaging/linux src tests |
    tar -czf "$stage/rpin-source.tar.gz" --transform='flags=r;s|^|rpin/|' --null --no-recursion -T -

cp packaging/arch/PKGBUILD "$stage/PKGBUILD"
export PKGDEST="$repo/target/arch"
mkdir -p "$PKGDEST"

cd "$stage"
makepkg --geninteg >> PKGBUILD
makepkg --force "$@"
