#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
# SPDX-License-Identifier: AGPL-3.0-or-later

set -euo pipefail

header="SPDX-License-Identifier: AGPL-3.0-or-later"
missing=0

while IFS= read -r file; do
  if ! head -n 5 "$file" | grep -qF "$header"; then
    echo "Missing SPDX header: $file"
    missing=1
  fi
done < <(git ls-files -- '*.rs' '*.toml' '*.sql' '*.ftl' '*.yml' '*.yaml' '*.sh' '*.ps1' \
  '*.js' '*.mjs' '*.cjs' '*.ts' '*.tsx' '*.jsx' '*.css' '*.html' '*.j2')

if [ "$missing" -eq 0 ]; then
  echo "Every code file has the SPDX header."
fi
exit "$missing"
