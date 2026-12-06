#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
# SPDX-License-Identifier: AGPL-3.0-or-later

set -euo pipefail

commit="c205c36a445bff37f8e58a9ec829105cd4975c58"
expected="424a3e03a17df0a2bc2b3ca749d81b04e79d59cb7aeec8876a5a3f308d0caf51"
url="https://raw.githubusercontent.com/danielmiessler/SecLists/$commit/Passwords/Common-Credentials/xato-net-10-million-passwords-1000000.txt"
minimum_entries=3000

root="$(cd "$(dirname "$0")/.." && pwd)"
output="$root/crates/ateneo-core/data/common-passwords.txt"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 \
  --output "$work/source.txt" "$url"

actual="$(sha256sum "$work/source.txt" | cut -d ' ' -f 1)"
if [ "$actual" != "$expected" ]; then
  echo "SHA-256 mismatch: expected $expected, got $actual" >&2
  exit 1
fi

tr -d '\r' < "$work/source.txt" \
  | LC_ALL=C awk 'length($0) >= 15 && length($0) <= 256' > "$work/lines.txt"

if LC_ALL=C grep -q '[^ -~]' "$work/lines.txt"; then
  echo "The list has characters outside printable ASCII" >&2
  exit 1
fi

LC_ALL=C tr 'A-Z' 'a-z' < "$work/lines.txt" \
  | LC_ALL=C sort -u > "$work/common-passwords.txt"

count="$(wc -l < "$work/common-passwords.txt" | tr -d ' ')"
if [ "$count" -lt "$minimum_entries" ]; then
  echo "Only $count passwords left; at least $minimum_entries are needed" >&2
  exit 1
fi

mkdir -p "$(dirname "$output")"
cp "$work/common-passwords.txt" "$output"
echo "$count passwords written to crates/ateneo-core/data/common-passwords.txt"
