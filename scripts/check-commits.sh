#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
# SPDX-License-Identifier: AGPL-3.0-or-later

set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "Usage: $0 <revision range>"
  exit 2
fi

pattern='^(feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)(\([a-z0-9._/-]+\))?!?: [^ ]'
failed=0
count=0

for sha in $(git rev-list --no-merges "$1"); do
  count=$((count + 1))
  short=$(git rev-parse --short "$sha")
  subject=$(git log -1 --format=%s "$sha")
  name=$(git log -1 --format=%an "$sha")

  if ! grep -qE "$pattern" <<<"$subject"; then
    echo "$short is not a Conventional Commit: $subject"
    failed=1
  fi

  body=$(git log -1 --format=%B "$sha")

  if ! grep -qF "Signed-off-by: $name <" <<<"$body"; then
    echo "$short has no DCO sign-off from its author ($name): $subject"
    failed=1
  fi

  if grep -qiE '^[[:space:]]*co-authored-by:' <<<"$body"; then
    echo "$short has a Co-Authored-By line: $subject"
    failed=1
  fi
done

if [ "$failed" -eq 0 ]; then
  echo "$count commits follow Conventional Commits, carry a DCO sign-off and have no Co-Authored-By line."
fi
exit "$failed"
