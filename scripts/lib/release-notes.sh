# shellcheck shell=bash
# Shared by the PR check and the version bump, so both read notes the same way.
#
# Notes are the bullets of the last "Release Notes:" section. A wrapped bullet is
# joined into one line. The first paragraph that is not a bullet ends the section;
# only Co-authored-by and Signed-off-by trailers may follow it.

# Prints the entries, one per line.
release_notes_entries() {
  _release_notes_scan entries
}

# Prints one line per formatting problem that could hide an entry, such as a
# nested bullet or text after the section.
release_notes_problems() {
  _release_notes_scan problems
}

_release_notes_scan() {
  awk -v want="$1" '
    function trailer(line) { return tolower(line) ~ /^(co-authored-by|signed-off-by):/ || line ~ /^-{3,}$/ }
    { sub(/\r$/, "") }
    tolower($0) ~ /^release notes:[[:space:]]*$/ { inside = 1; done = 0; out = ""; probs = ""; cur = ""; gap = 0; next }
    !inside { next }
    /^[[:space:]]*$/ { if (cur != "") gap = 1; next }
    done { if (!trailer($0)) probs = probs "text after the release notes: " $0 "\n"; next }
    /^- / { if (cur != "") out = out cur "\n"; cur = $0; gap = 0; next }
    /^[[:space:]]*[-*+][[:space:]]/ { probs = probs "nested or non-dash bullet: " $0 "\n"; next }
    {
      if (cur == "" || gap) {
        if (cur != "") out = out cur "\n"
        cur = ""
        done = 1
        if (!trailer($0)) probs = probs "text after the release notes: " $0 "\n"
        next
      }
      sub(/^[[:space:]]+/, "")
      cur = cur " " $0
    }
    END {
      if (cur != "") out = out cur "\n"
      printf "%s", (want == "entries" ? out : probs)
    }
  '
}

# Prints the kind of one entry: na, breaking or note. A prefix matches in any
# case and may be bold, so "- **Breaking:** ..." counts.
release_notes_kind() {
  local text
  text=$(printf '%s' "${1#-}" | tr '[:upper:]' '[:lower:]')
  text=${text#"${text%%[![:space:]]*}"}
  text=${text#\*\*}
  case $text in
    n/a | n/a[!a-z0-9]*) echo na ;;
    breaking:* | breaking\*\*:*) echo breaking ;;
    *) echo note ;;
  esac
}

# Reads the notes of the commits in <range> into RN_BREAKING and RN_OTHER, and
# the commits to check by hand into RN_SKIPPED.
collect_release_notes() {
  local range=$1 repo_url=$2
  local log record subject pr entries entry problems
  RN_BREAKING=()
  RN_OTHER=()
  RN_SKIPPED=()

  log=$(mktemp)
  # A merge carries the notes itself, not the commits it brings in.
  git log --first-parent --reverse --format='%s%n%b%x1e' "$range" > "$log"
  while IFS= read -r -d $'\x1e' record; do
    record=${record#$'\n'}
    subject=${record%%$'\n'*}
    pr=$(sed -n 's/.*(#\([0-9][0-9]*\))$/\1/p' <<< "$subject")
    entries=$(release_notes_entries <<< "$record")
    problems=$(release_notes_problems <<< "$record")
    [[ -z "$problems" ]] || RN_SKIPPED+=("malformed notes: $subject")
    if [[ -z "$entries" ]]; then
      RN_SKIPPED+=("no notes: $subject")
      continue
    fi
    while IFS= read -r entry; do
      case $(release_notes_kind "$entry") in
        na) RN_SKIPPED+=("N/A: $subject") ;;
        breaking) RN_BREAKING+=("$entry${pr:+ ([#$pr]($repo_url/pull/$pr))}") ;;
        *) RN_OTHER+=("$entry${pr:+ ([#$pr]($repo_url/pull/$pr))}") ;;
      esac
    done <<< "$entries"
  done < "$log"
  rm -f "$log"
}

# Succeeds when CHANGELOG.md has an exact "## <version>" heading.
changelog_has_version() {
  local version=$1
  local file=${2:-CHANGELOG.md}
  [[ -f "$file" ]] || return 1
  awk -v ver="$version" '
    { sub(/\r$/, "") }
    $1 == "##" && $2 == ver { found = 1; exit }
    END { exit !found }
  ' "$file"
}

# Prints the trimmed body under "## <version>" up to the next "## " heading.
changelog_section() {
  local version=$1
  local file=${2:-CHANGELOG.md}
  [[ -f "$file" ]] || return 0
  awk -v ver="$version" '
    { sub(/\r$/, "") }
    $1 == "##" && $2 == ver { inside = 1; next }
    inside && /^##[[:space:]]/ { exit }
    inside { lines[++n] = $0 }
    END {
      start = 1
      while (start <= n && lines[start] ~ /^[[:space:]]*$/) start++
      end = n
      while (end >= start && lines[end] ~ /^[[:space:]]*$/) end--
      for (i = start; i <= end; i++) print lines[i]
    }
  ' "$file"
}
