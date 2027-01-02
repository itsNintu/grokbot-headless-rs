#!/usr/bin/env bash
# Copy the Omarchy recipe for the current commit, with its checksum, without creating a tag.
set -euo pipefail

if [[ $# != 1 ]]; then
  echo "Usage: $0 NEW_DIRECTORY" >&2
  exit 2
fi

repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
commit=$(git -C "$repo" rev-parse HEAD)
# Match makepkg's calc_checksum_git for a tag pointing to this commit.
# The checksum belongs outside the tree whose archive it describes.
sum=$(git -C "$repo" -c core.abbrev=no archive --format tar "$commit" | sha256sum)
sum=${sum%% *}
[[ $sum =~ ^[a-f0-9]{64}$ ]]

mkdir -- "$1"
git -C "$repo" archive "$commit:packaging/omarchy/grokbot-headless-rs" | tar -x -C "$1"
cd -- "$1"
sed -i "s/^sha256sums=('SKIP')$/sha256sums=('$sum')/" PKGBUILD
grep -Fxq "sha256sums=('$sum')" PKGBUILD
echo "Staged the recipe for $commit in $PWD"
