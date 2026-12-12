#!/usr/bin/env bash
# Documentation hygiene: every relative link resolves, and every .md is reachable from the two
# index files. A doc nobody links is a doc nobody reads, and a dangling link is worse than no doc.
#
# Run from anywhere: paths are resolved against the repository root.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

fail=0

# 1. Every relative markdown link points at something that exists.
while IFS= read -r file; do
  while IFS= read -r link; do
    target="${link%%#*}"
    [ -z "$target" ] && continue
    case "$target" in
      http://* | https://* | mailto:* | /*) continue ;;
    esac
    dir="$(dirname "$file")"
    if [ ! -e "$dir/$target" ]; then
      echo "dangling: $file -> $target"
      fail=1
    fi
  done < <(grep -oE '\]\([^)]+\)' "$file" | sed -E 's/^\]\(//; s/\)$//')
done < <(git ls-files '*.md' | grep -v -E '^(target|web/node_modules)/')

# 2. Every .md is reachable from README.md, docs/README.md, or is a crate-local note that the
#    README's table already names.
for file in $(git ls-files '*.md'); do
  case "$file" in
    README.md | docs/README.md) continue ;;
  esac
  base="$(basename "$file")"
  if ! grep -qF "$base" README.md && ! grep -qF "$base" docs/README.md; then
    # Crate-local notes may be named without the directory prefix.
    if ! grep -qF "$(dirname "$file")/$base" README.md; then
      echo "unreachable: $file (link it from README.md or docs/README.md)"
      fail=1
    fi
  fi
done

# 3. The index must not promise files that are not there.
while IFS= read -r listed; do
  # Links inside docs/README.md are relative to docs/, except the ones that climb out.
  case "$listed" in
    ../*) resolved="${listed#../}" ;;
    *) resolved="docs/$listed" ;;
  esac
  [ -e "$resolved" ] || {
    echo "docs/README.md names a missing file: $resolved"
    fail=1
  }
done < <(grep -oE '\]\([a-zA-Z0-9_./-]+\.md\)' docs/README.md | sed -E 's/^\]\(//; s/\)$//' | sort -u || true)

if [ "$fail" -ne 0 ]; then
  echo "docs-check: failed"
  exit 1
fi
echo "docs-check: ok ($(git ls-files '*.md' | wc -l | tr -d ' ') documents)"
