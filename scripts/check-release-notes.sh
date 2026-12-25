#!/usr/bin/env bash
# Checks the "Release Notes:" section of a PR body read from stdin.
# Usage: bash scripts/check-release-notes.sh < body.md
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib/release-notes.sh

body=$(cat)
entries=$(release_notes_entries <<< "$body")
problems=$(release_notes_problems <<< "$body")

fail() {
  printf '::error::%s\n' "$1"
  cat << 'HELP'
End the PR description with a release notes section:

Release Notes:

- Fixed the clipboard list losing its place after pinning an entry.

Use one top-level "- " bullet per change, or "- N/A" alone when users won't
notice the change. Start an entry with "Breaking:" when something they rely on
stops working. Nothing but Co-authored-by trailers may follow the section.
HELP
  exit 1
}

[[ -n "$entries" ]] || fail "This PR has no release notes."
[[ -z "$problems" ]] || fail "Fix the release notes formatting: ${problems//$'\n'/; }"
count=0
has_na=false
while IFS= read -r entry; do
  count=$((count + 1))
  [[ $(release_notes_kind "$entry") == na ]] && has_na=true
  text=${entry#- }
  text=${text#"${text%%[![:space:]]*}"}
  lower=$(printf '%s' "$text" | tr '[:upper:]' '[:lower:]')
  if [[ -z "$text" || "$lower" =~ ^(n/a\ or\ )?added/fixed/improved/changed ]]; then
    fail "Replace the release notes placeholder with N/A or a sentence for users."
  fi
done <<< "$entries"
if $has_na && ((count > 1)); then
  fail "N/A must be the only release note."
fi
echo "Release notes:"
printf '%s\n' "$entries"
