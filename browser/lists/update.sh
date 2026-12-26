#!/bin/sh
# Fetches the current EasyList. Refuses anything that doesn't look like it.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
new=$(mktemp)
trap 'rm -f "$new"' EXIT
curl -fsS -m 60 -o "$new" https://easylist.to/easylist/easylist.txt
head -1 "$new" | grep -q '^\[Adblock Plus' || { echo "not a filter list" >&2; exit 1; }
[ "$(wc -l < "$new")" -gt 40000 ] || { echo "suspiciously short: kept the old list" >&2; exit 1; }
cat "$new" > "$here/easylist.txt"
grep -m1 '^! Version' "$here/easylist.txt"
