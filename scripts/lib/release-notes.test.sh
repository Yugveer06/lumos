#!/usr/bin/env bash
# Tests for release-notes.sh and check-release-notes.sh.
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/lib/release-notes.sh

failures=0
expect_entries() {
  local name=$1 body=$2 want=$3 got
  got=$(printf '%b' "$body" | release_notes_entries)
  if [[ "$got" != "$want" ]]; then
    printf 'FAIL %s\n  want: %q\n  got:  %q\n' "$name" "$want" "$got"
    failures=$((failures + 1))
  fi
}
expect_check() {
  local name=$1 body=$2 want=$3 got=pass
  printf '%b' "$body" | bash scripts/check-release-notes.sh > /dev/null 2>&1 || got=fail
  if [[ "$got" != "$want" ]]; then
    printf 'FAIL check %s: want %s, got %s\n' "$name" "$want" "$got"
    failures=$((failures + 1))
  fi
}

expect_entries "wrapped bullet and trailer" \
  'Summary\n\nRelease Notes:\n\n- Fixed a thing\n  across two lines\n- Breaking: removed X\n\nCo-authored-by: A <a@example.com>\n' \
  $'- Fixed a thing across two lines\n- Breaking: removed X'
expect_entries "last heading wins" \
  'See the Release Notes:\nRelease Notes:\n\n- old\n\nRelease Notes:\n\n- new\n' '- new'
expect_entries "CRLF" 'Release Notes:\r\n\r\n- Fixed CRLF\r\n' '- Fixed CRLF'
expect_entries "blank lines between bullets" 'Release Notes:\n\n- one\n\n- two\n' $'- one\n- two'
expect_entries "heading without bullets" 'Release Notes:\n\nTODO\n- not a note\n' ''
expect_entries "no heading" 'Just a summary\n- a list item\n' ''

expect_kind() {
  local got
  got=$(release_notes_kind "$1")
  if [[ "$got" != "$2" ]]; then
    printf 'FAIL kind of %q: want %s, got %s\n' "$1" "$2" "$got"
    failures=$((failures + 1))
  fi
}
expect_kind "- N/A" na
expect_kind "- n/a (tests only)" na
expect_kind "- Nailed it" note
expect_kind "- Breaking: Renamed X." breaking
expect_kind "- breaking: renamed x" breaking
expect_kind "- **Breaking:** Renamed X." breaking
expect_kind "- **Breaking**: Renamed X." breaking
expect_kind "- Fixed a breaking bug" note

expect_check "empty body" '' fail
expect_check "template placeholder" "$(cat .github/pull_request_template.md)" fail
expect_check "N/A" 'Summary\n\nRelease Notes:\n\n- N/A\n' pass
expect_check "real note" 'Release Notes:\n\n- Fixed overflow counting.\n' pass
expect_check "empty bullet" 'Release Notes:\n\n- \n' fail
expect_check "nested bullet under a note" 'Release Notes:\n\n- Fixed a crash.\n  - Fixed another.\n' fail
expect_check "Breaking after a paragraph" 'Release Notes:\n\n- Fixed a crash.\n\nAlso:\n\n- Breaking: renamed X\n' fail
expect_check "star bullet" 'Release Notes:\n\n- Fixed a crash.\n* Breaking: renamed X\n' fail
expect_check "N/A with another note" 'Release Notes:\n\n- N/A\n- Fixed another.\n' fail
expect_check "co-author trailer after notes" 'Release Notes:\n\n- Fixed a crash.\n\nCo-authored-by: A <a@example.com>\n' pass
expect_check "github squash divider before co-author" 'Release Notes:\n\n- Fixed a crash.\n\n---------\n\nCo-authored-by: A <a@example.com>\n' pass
expect_check "placeholder without N/A" 'Release Notes:\n\n- Added/Fixed/Improved/Changed ...\n' fail

changelog=$(mktemp)
scratch=$(mktemp -d)
trap 'rm -rf "$changelog" "$scratch"' EXIT
printf '# Changelog\n\n## 0.2.0 - 2026-12-25\n\n- New\n\n## [0.1.4](x) - 2026-08-12\n\n- Old\n' > "$changelog"
expect() {
  if [[ "$2" != "$3" ]]; then
    printf 'FAIL %s\n  want: %q\n  got:  %q\n' "$1" "$3" "$2"
    failures=$((failures + 1))
  fi
}
expect "changelog section" "$(changelog_section 0.2.0 "$changelog")" "- New"
expect "similar version" "$(changelog_has_version 0.2.00 "$changelog" && echo found)" ""
expect "old heading" "$(changelog_has_version 0.1.4 "$changelog" && echo found)" ""

git init --quiet -b main "$scratch"
commit() {
  git -C "$scratch" -c user.name=Test -c user.email=test@example.com -c commit.gpgsign=false \
    commit --quiet --allow-empty -m "$1" -m "$2"
}
commit "First" ""
commit "Add a thing (#7)" $'Release Notes:\n\n- Added a thing.'
commit "Tidy (#8)" $'Release Notes:\n\n- N/A'
commit "Drop X (#9)" $'Release Notes:\n\n- Breaking: removed X.'
commit "Direct" ""
pushd "$scratch" > /dev/null
collect_release_notes "HEAD~4..HEAD" "https://example.com/r"
popd > /dev/null
expect "notes" "${RN_OTHER[*]}" "- Added a thing. ([#7](https://example.com/r/pull/7))"
expect "breaking notes" "${RN_BREAKING[*]}" "- Breaking: removed X. ([#9](https://example.com/r/pull/9))"
expect "left out" "${RN_SKIPPED[*]}" "N/A: Tidy (#8) no notes: Direct"

if ((failures)); then
  printf '%d failed\n' "$failures"
  exit 1
fi
echo "release notes tests passed"
