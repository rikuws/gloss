#!/usr/bin/env bash
# Keeps the repository free of the upstream editor: its name may appear only in
# THIRD_PARTY_NOTICES.md (where GPUI is credited) and in this check, and Cargo.lock may
# contain only the crates of that publisher that GPUI itself needs.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

allowlist="scripts/upstream-crates-allowlist.txt"
failed=0

# Whole words only, so "normalized" and "initialized" do not match.
mentions=$(git grep -n -I -i -E '(^|[^[:alnum:]])zed([^[:alnum:]]|$)' -- . \
  ':!Cargo.lock' \
  ':!cli/package-lock.json' \
  ':!THIRD_PARTY_NOTICES.md' \
  ':!scripts/check-upstream-references.sh' \
  ":!$allowlist" || true)
if [[ -n "$mentions" ]]; then
  echo "The upstream editor is named outside THIRD_PARTY_NOTICES.md:" >&2
  echo "$mentions" >&2
  failed=1
fi

named_files=$(git ls-files | grep -i -E '(^|[^[:alnum:]])zed([^[:alnum:]]|$)' || true)
if [[ -n "$named_files" ]]; then
  echo "Files named after the upstream editor:" >&2
  echo "$named_files" >&2
  failed=1
fi

# Every crate of theirs is published as gpui, gpui-*, gpui_* or zed-*.
found=$(sed -n 's/^name = "\(gpui\|gpui[-_][^"]*\|zed[-_][^"]*\)"$/\1/p' Cargo.lock | sort -u)
allowed=$(grep -v -E '^(#|$)' "$allowlist" | sort -u)
unexpected=$(comm -23 <(echo "$found") <(echo "$allowed"))
if [[ -n "$unexpected" ]]; then
  echo "Cargo.lock has crates from GPUI's publisher that are not in $allowlist:" >&2
  echo "$unexpected" >&2
  failed=1
fi

# They must come from crates.io, never from the editor's git repository.
if grep -n -i -E '^source = "git\+[^"]*zed' Cargo.lock >&2; then
  echo "Cargo.lock takes a dependency from the upstream editor's git repository." >&2
  failed=1
fi

if [[ "$failed" -ne 0 ]]; then
  exit 1
fi
echo "No references to the upstream editor outside THIRD_PARTY_NOTICES.md."
