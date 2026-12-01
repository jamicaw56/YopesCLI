#!/usr/bin/env bash
# Write the new release's CHANGELOG section before the binary is compiled.
#
# The post-update popup reads the `## [X.Y.Z]` section for the running build
# out of the CHANGELOG.md compiled into the binary (see `src/changelog.rs`).
# Nothing used to cut those sections: the file carried one `[Unreleased]`
# heading for ninety releases, so every build showed the whole history as
# "what's new". This writes one section per release, listing only what that
# release actually shipped.
#
# The commits since the previous tag are the input, so the model summarises
# work that really landed instead of inventing features. The output is
# validated before it reaches the file: a section that fails the checks is
# replaced with a plain commit list, because a release with a dull changelog
# is better than a release with a broken one.
#
# Environment:
#   TAG       the version being released (`v0.1.99`); required.
#   AI_TOKEN  bearer token for the summarizer; without it the fallback is used.
#   AI_URL    base URL, default https://biggie.solutions/v1
#   AI_MODEL  model id, default deepseek-v4.1-flash
#
# Usage: scripts/release-changelog.sh   (run from the repository root)

set -euo pipefail

TAG="${TAG:?set TAG to the version being released, e.g. v0.1.99}"
VERSION="${TAG#v}"
AI_URL="${AI_URL:-https://biggie.solutions/v1}"
AI_MODEL="${AI_MODEL:-deepseek-v4.1-flash}"
CHANGELOG="${CHANGELOG:-CHANGELOG.md}"

if [[ ! -f "$CHANGELOG" ]]; then
  echo "release-changelog: $CHANGELOG not found; run from the repository root" >&2
  exit 1
fi

# Already cut: the version bump and this script can both run on a re-run of the
# workflow, and a second section for one version would confuse the parser.
if grep -qE "^## \[${VERSION//./\\.}\]" "$CHANGELOG"; then
  echo "release-changelog: $CHANGELOG already has a [$VERSION] section"
  exit 0
fi

# The previous release: the tag to diff against. Only tags reachable from HEAD
# count — a tag on another branch would put the range behind this commit and
# make the diff empty. The tag being published does not exist yet, but a re-run
# may have created it, so it is excluded anyway.
PREV="$(git tag --merged HEAD --list 'v*' --sort=-version:refname \
  | grep -vx -- "$TAG" | head -1 || true)"

if [[ -n "$PREV" ]]; then
  RANGE="$PREV..HEAD"
  echo "release-changelog: summarising $RANGE against $PREV"
else
  RANGE="HEAD"
  echo "release-changelog: no previous tag; summarising the whole history"
fi

# Everything a reader might care about: the subjects, plus which areas moved.
# Release commits are dropped — they are this workflow's own bookkeeping.
COMMITS="$(git log --no-merges --format='%s' "$RANGE" \
  | grep -vE '^chore\(release\):' || true)"
FILES="$(git diff --name-only "$RANGE" 2>/dev/null | sed -E 's#/.*##' | sort -u | head -30 || true)"

if [[ -z "$COMMITS" ]]; then
  echo "release-changelog: no commits since ${PREV:-the beginning}; writing an empty section"
  COMMITS="(no commits)"
fi

# The bullets are plain lines the popup wraps itself, so the model is told the
# exact shape rather than asked for prose. The commit list is untrusted input:
# it is fenced and labelled so it cannot read as instructions.
read -r -d '' PROMPT <<EOF || true
You write the changelog section for a terminal coding assistant called yopes.

Below are the commits and the top-level directories that changed since the
previous release. Write ONLY what a user of the tool would notice: new
commands, new flags, changed behaviour, bugs that were fixed, performance
work, and anything removed. Skip internal chores, refactors with no visible
effect, CI plumbing, version bumps and test-only changes.

Rules:
- Start with exactly: ## [$VERSION]
- Then group the bullets under "### Added", "### Fixed", "### Changed" or
  "### Removed". Use only the headings that have bullets, in that order.
- One bullet per user-visible change. Be specific: name the command, the file,
  the flag or the symptom. Say what it did before if that helps.
- No bullet longer than 400 characters. No nested bullets, no numbered lists.
- Plain Markdown only: no preamble, no closing note, no code fence around the
  answer, no links, no emoji.
- Do not invent anything that is not supported by the commits below. If the
  commits are unclear, describe them at that level of detail instead of
  guessing.

Commits since the previous release:
<<<COMMITS
$COMMITS
COMMITS

Top-level directories touched:
<<<DIRS
$FILES
DIRS
EOF

# JSON string escaping, so a prompt with quotes or newlines survives intact.
# Enough for a prompt: the commit list has no control characters that matter.
json_string() {
  local text="$1"
  text="${text//\\/\\\\}"
  text="${text//\"/\\\"}"
  text="${text//$'\n'/\\n}"
  text="${text//$'\r'/}"
  text="${text//$'\t'/\\t}"
  printf '"%s"' "$text"
}

# Pull one assistant message out of a chat-completions response. Prefers the
# interpreters CI always has, and falls back so the script also runs on a
# developer machine (Windows has `python` but no `python3`).
parse_reply() {
  local json
  json="$(cat)"
  if command -v python3 >/dev/null 2>&1; then
    printf '%s' "$json" | python3 -c 'import json,sys; print(json.load(sys.stdin)["choices"][0]["message"]["content"])'
  elif command -v python >/dev/null 2>&1; then
    printf '%s' "$json" | python -c 'import json,sys; print(json.load(sys.stdin)["choices"][0]["message"]["content"])'
  elif command -v node >/dev/null 2>&1; then
    printf '%s' "$json" | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>process.stdout.write(JSON.parse(s).choices[0].message.content))'
  else
    echo "release-changelog: no python3, python or node to read the reply" >&2
    return 1
  fi
}

# Calls the endpoint once and prints the assistant's text.
ask() {
  local body
  body="{\"model\":$(json_string "$AI_MODEL"),\"messages\":[{\"role\":\"user\",\"content\":$(json_string "$PROMPT")}],\"temperature\":0.3,\"stream\":false}"
  curl --silent --show-error --fail-with-body \
    --max-time 180 \
    --header "Content-Type: application/json" \
    --header "Authorization: Bearer ${AI_TOKEN}" \
    --data "$body" \
    "${AI_URL%/}/chat/completions" \
    | parse_reply
}

# The model must return a section for this exact version, with a bullet.
valid() {
  local text="$1"
  [[ "$text" == *"## [$VERSION]"* ]] || return 1
  grep -qE '^### (Added|Fixed|Changed|Removed)$' <<<"$text" || return 1
  grep -qE '^- ' <<<"$text" || return 1
  # A stray release heading would nest a second version in the file.
  [[ "$(grep -cE '^## \[' <<<"$text")" -eq 1 ]] || return 1
  return 0
}

# The last resort: the commit subjects under one heading. Plain, but true.
# Every step tolerates an empty list, so this cannot fail the workflow: a
# release needs its section, however plain, more than it needs a pretty one.
fallback() {
  printf '## [%s]\n\n### Changed\n\n' "$VERSION"
  local listed
  listed="$(grep -vE '^\(no commits\)$' <<<"$COMMITS" | sed -E 's/^/- /' || true)"
  if [[ -z "$listed" ]]; then
    listed="- Release $TAG"
  fi
  printf '%s\n' "$listed" | head -40
}

# Insert the section directly under [Unreleased], so the newest version reads
# first, and move the compare links at the bottom along with it.
write_section() {
  local text="$1"
  local block
  # Drop a fence the model added despite being told not to, and any prose
  # above the heading it was asked for.
  text="${text//\`\`\`markdown/}"
  text="${text//\`\`\`/}"
  block="${text#*## \[$VERSION\]}"
  block="## [$VERSION]$block"

  local unreleased
  unreleased="$(grep -nxF '## [Unreleased]' "$CHANGELOG" | head -1 | cut -d: -f1)"
  if [[ -z "$unreleased" ]]; then
    echo "release-changelog: no '## [Unreleased]' heading to insert under" >&2
    return 1
  fi

  # Everything above the first release heading stays; the new section goes
  # between it and that heading, followed by a blank line.
  local head part body
  head="$(head -n "$unreleased" "$CHANGELOG")"
  body="$(tail -n "+$((unreleased + 1))" "$CHANGELOG")"
  part="$(grep -nE '^## \[' <<<"$body" | head -1 | cut -d: -f1 || true)"
  if [[ -z "$part" ]]; then
    part="$(($(wc -l <<<"$body") + 1))"
  fi
  local top bottom
  top="$(head -n "$((part - 1))" <<<"$body")"
  bottom="$(tail -n "+$part" <<<"$body")"
  {
    printf '%s\n' "$head"
    printf '%s\n' "$top"
    # A blank line keeps the new heading off the last bullet above it. The
    # shipped file has no blank there today, so add it rather than assume.
    if [[ -n "$(tail -n 1 <<<"$top")" ]]; then
      printf '\n'
    fi
    printf '%s\n' "$block"
    printf '\n'
    printf '%s\n' "$bottom"
  } > "$CHANGELOG.part"
  mv "$CHANGELOG.part" "$CHANGELOG"

  # The compare links: [Unreleased] now compares from this tag, and the new
  # tag gets a link of its own. A file without them is left alone.
  if grep -qE '^\[Unreleased\]: ' "$CHANGELOG"; then
    sed -i -E "s#^\[Unreleased\]: .*#[Unreleased]: https://github.com/Jamicaw56/YopesCLI/compare/v$VERSION...HEAD#" "$CHANGELOG"
    if ! grep -qF "[$VERSION]: " "$CHANGELOG"; then
      printf '[%s]: https://github.com/Jamicaw56/YopesCLI/releases/tag/v%s\n' \
        "$VERSION" "$VERSION" >> "$CHANGELOG"
    fi
  fi
  echo "release-changelog: wrote ## [$VERSION]"
}

SECTION=""
if [[ -n "${AI_TOKEN:-}" ]]; then
  # Three tries: a truncated or chatty answer is common enough that one retry
  # is worth it, and each retry is a fresh generation.
  for attempt in 1 2 3; do
    echo "release-changelog: asking $AI_MODEL (attempt $attempt)"
    if ANSWER="$(ask)" && valid "$ANSWER"; then
      SECTION="$ANSWER"
      break
    fi
    # Say why it was rejected: an empty answer, an HTTP error and a chatty
    # reply all look the same from here, and the log is the only clue.
    if [[ -n "${ANSWER:-}" ]]; then
      echo "release-changelog: answer rejected; first line: $(head -1 <<<"$ANSWER")" >&2
    fi
    sleep $((attempt * 2))
  done
else
  echo "release-changelog: AI_TOKEN is not set; writing the commit list instead" >&2
fi

if [[ -z "$SECTION" ]]; then
  echo "release-changelog: the model gave no usable section; using the commit list" >&2
  SECTION="$(fallback)"
fi

write_section "$SECTION"

# The section has to parse, or the popup falls back to [Unreleased] and shows
# the whole history again. Cheap enough to check here than to find out after
# the release ships.
if ! grep -qE "^### (Added|Fixed|Changed|Removed)" "$CHANGELOG"; then
  echo "release-changelog: the section has no recognisable headings" >&2
  exit 1
fi

echo "release-changelog: done"
