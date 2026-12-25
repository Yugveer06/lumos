#!/usr/bin/env bash
# Prepares a release: raises the version, drafts the CHANGELOG section from the
# release notes merged since the last release, and opens a PR with both. Merging
# it builds a draft release, which users get once it is published by hand.
#
# Usage: bash scripts/bump-version.sh <patch|minor|major|X.Y.Z> [--local]
#   --local  don't sync with origin, push or open the PR
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib/manifest.sh
source scripts/lib/release-notes.sh

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

level=${1:-}
local_only=false
[[ "${2:-}" != --local ]] || local_only=true
[[ -n "$level" ]] || die "usage: $0 <patch|minor|major|X.Y.Z> [--local]"
[[ -z $(git status --porcelain) ]] || die "commit or stash your changes first"
if ! $local_only; then
  [[ $(git branch --show-current) == main ]] || die "run this on main"
  git pull --quiet --ff-only --tags origin main
fi

current=$(manifest_value version < Cargo.toml)
IFS=. read -r major minor patch <<< "$current"
case $level in
  patch) next="$major.$minor.$((patch + 1))" ;;
  minor) next="$major.$((minor + 1)).0" ;;
  major) next="$((major + 1)).0.0" ;;
  [0-9]*.[0-9]*.[0-9]*) next=$level ;;
  *) die "unknown level '$level'" ;;
esac
! changelog_has_version "$next" || die "CHANGELOG.md already has a section for $next"

last_tag=$(git describe --tags --abbrev=0 --match 'lumos-v*')
collect_release_notes "$last_tag..HEAD" "$(manifest_value repository < Cargo.toml)"
if ((${#RN_BREAKING[@]})) && [[ "$level" == patch ]]; then
  die "there are breaking changes since $last_tag; release a minor version"
fi
notes=("${RN_BREAKING[@]}" "${RN_OTHER[@]}")
((${#notes[@]})) || die "nothing users would notice has changed since $last_tag"

branch=release/v$next
git switch --quiet -c "$branch"
sed -i "s/^version = \"$current\"/version = \"$next\"/" Cargo.toml
[[ $(manifest_value version < Cargo.toml) == "$next" ]] || die "could not change the version in Cargo.toml"
cargo update --workspace --quiet
{
  sed '/^## /,$d' CHANGELOG.md
  printf '## %s - %s\n\n' "$next" "$(date -u +%Y-%m-%d)"
  printf '%s\n' "${notes[@]}"
  printf '\n'
  sed -n '/^## /,$p' CHANGELOG.md
} > CHANGELOG.md.new
mv CHANGELOG.md.new CHANGELOG.md
git commit --quiet -m "Release v$next" -m $'Release Notes:\n\n- N/A' Cargo.toml Cargo.lock CHANGELOG.md

printf 'Prepared v%s on %s.\n' "$next" "$branch"
if ((${#RN_SKIPPED[@]})); then
  printf 'Left out of the changelog, check that these are right:\n'
  printf '  %s\n' "${RN_SKIPPED[@]}"
fi
$local_only && exit 0
git push --quiet -u origin "$branch"
gh pr create --base main --head "$branch" --title "Release v$next" --body "Merging this builds v$next as a draft release. Edit CHANGELOG.md here first if it needs it.

Release Notes:

- N/A"
