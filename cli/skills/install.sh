#!/bin/sh
# Installs the Gloss agent skills (the folders beside this script) for Copilot CLI.
#
#   sh install.sh             # into ~/.copilot/skills
#   sh install.sh <dir>       # into another skills folder
#
# Replaces earlier copies of these skills only; other skills in the folder are left alone.
# Ships in each GitHub release as gloss-skills-<version>.tar.gz, and works from a checkout.
set -eu

here="$(cd "$(dirname "$0")" && pwd)"
dest="${1:-$HOME/.copilot/skills}"
mkdir -p "$dest"
# Installing replaces what is there: never over the folder the skills are being read from.
if [ "$(cd "$dest" && pwd -P)" = "$(cd "$here" && pwd -P)" ]; then
    echo "$dest is where these skills already are; choose another folder" >&2
    exit 1
fi

# The skills were called reviewal-pr and reviewal-review until 2026-12-18.
for old in reviewal-pr reviewal-review; do
    if [ -f "$dest/$old/SKILL.md" ]; then
        rm -rf "${dest:?}/$old"
        echo "Removed $old (now gloss-${old#reviewal-})"
    fi
done

installed=0
for skill in "$here"/*/; do
    [ -f "$skill/SKILL.md" ] || continue
    name="$(basename "$skill")"
    rm -rf "${dest:?}/$name"
    cp -R "$skill" "$dest/$name"
    echo "Installed $name -> $dest/$name"
    installed=$((installed + 1))
done

if [ "$installed" -eq 0 ]; then
    echo "No skills found beside $0" >&2
    exit 1
fi

if ! command -v gloss >/dev/null 2>&1; then
    echo
    echo "Note: the skills run the \`gloss\` command, which is not on your PATH yet."
    echo "Install it from a checkout: cd cli && npm ci && npm run build && npm link"
fi
