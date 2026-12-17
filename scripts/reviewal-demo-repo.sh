#!/bin/bash
# Builds a scratch repository with a walkthrough, notes and agent blame, for UI review and
# screenshots:
#
#   (cd cli && npm ci && npm run build)
#   scripts/reviewal-demo-repo.sh /tmp/demo-repo
#   REVIEWAL_DEMO_STEP=1 cargo run -p reviewal_app -- /tmp/demo-repo
#
# The CLI is this checkout's cli/dist/cli.js when it is built, else `reviewal` on PATH. To use
# another one, set REVIEWAL_CLI to its command line (split on spaces, so no spaces in its paths).
set -euo pipefail
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
if [ -n "${REVIEWAL_CLI:-}" ]; then
  read -r -a CLI <<< "$REVIEWAL_CLI"
elif [ -f "$HERE/../cli/dist/cli.js" ]; then
  CLI=(node "$HERE/../cli/dist/cli.js")
else
  CLI=(reviewal)
fi
R=${1:-/tmp/reviewal-demo-repo}
if [ -e "$R" ] && [ ! -e "$R/.reviewal-demo" ]; then
  echo "$R exists and is not a demo repository; choose another path" >&2
  exit 1
fi
rm -rf "$R"; mkdir -p "$R/src/util" "$R/test"
# Absolute from here on: the path may have been relative to where the script was started.
R=$(cd "$R" && pwd)
cd "$R"; touch .reviewal-demo
cli() { "${CLI[@]}" -C "$R" "$@"; }
git init -q -b main; git config user.name "Dana"; git config user.email dana@example.com
# A scratch repository: never ask for a signing key.
git config commit.gpgsign false
cat > src/auth.ts <<'TS'
import { createHmac } from "node:crypto";
import { loadSecret } from "./config";

export interface Session {
  user: string;
  expires: number;
}

export function sign(session: Session): string {
  const payload = Buffer.from(JSON.stringify(session)).toString("base64url");
  const mac = createHmac("sha256", loadSecret()).update(payload).digest("hex");
  return `${payload}.${mac}`;
}

export function verify(token: string): Session | null {
  const [payload, mac] = token.split(".");
  const expected = createHmac("sha256", loadSecret()).update(payload).digest("hex");
  if (mac == expected) {
    return JSON.parse(Buffer.from(payload, "base64url").toString());
  }
  return null;
}
TS
cat > src/config.ts <<'TS'
export function loadSecret(): string {
  return process.env.SESSION_SECRET ?? "dev-secret";
}
TS
cat > src/util/time.ts <<'TS'
export const now = (): number => Math.floor(Date.now() / 1000);
TS
cat > test/auth.test.ts <<'TS'
import { test } from "node:test";
import assert from "node:assert/strict";
import { sign, verify } from "../src/auth";

test("round trip", () => {
  const token = sign({ user: "dana", expires: 2e9 });
  assert.equal(verify(token)?.user, "dana");
});
TS
printf '# demo\n\nSession tokens for the demo service.\n' > README.md
git add -A; git commit -qm "Session tokens"
git checkout -qb harden-tokens
cat > src/auth.ts <<'TS'
import { createHmac, timingSafeEqual } from "node:crypto";
import { loadSecret } from "./config";
import { now } from "./util/time";

export interface Session {
  user: string;
  expires: number;
}

export function sign(session: Session): string {
  const payload = Buffer.from(JSON.stringify(session)).toString("base64url");
  const mac = createHmac("sha256", loadSecret()).update(payload).digest("hex");
  return `${payload}.${mac}`;
}

export function verify(token: string): Session | null {
  const [payload, mac] = token.split(".");
  if (!payload || !mac) return null;
  const expected = createHmac("sha256", loadSecret()).update(payload).digest("hex");
  const a = Buffer.from(mac, "hex");
  const b = Buffer.from(expected, "hex");
  if (a.length !== b.length || !timingSafeEqual(a, b)) {
    return null;
  }
  const session: Session = JSON.parse(Buffer.from(payload, "base64url").toString());
  if (session.expires <= now()) {
    return null;
  }
  return session;
}
TS
cat > src/config.ts <<'TS'
export function loadSecret(): string {
  const secret = process.env.SESSION_SECRET;
  if (!secret) {
    throw new Error("SESSION_SECRET is not set");
  }
  return secret;
}
TS
cat >> test/auth.test.ts <<'TS'

test("expired tokens are rejected", () => {
  const token = sign({ user: "dana", expires: 1 });
  assert.equal(verify(token), null);
});
TS
export REVIEWAL_AGENT=claude-code REVIEWAL_MODEL=claude-opus-4 REVIEWAL_SESSION=s-demo
cli blame record --prompt "Harden session tokens" >/dev/null
git add -A; git commit -qm "Harden token verification"
cli blame attach >/dev/null
W=$(cli walkthrough create main --title "Harden session tokens" --json | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d.get("walkthroughId") or d.get("id"))')
cli walkthrough step "$W" src/auth.ts:20-24 -m "Compare MACs in constant time.

\`mac == expected\` returned as soon as one character differed, which leaks how much of the MAC was right. \`timingSafeEqual\` needs equal lengths, so the length check comes first." >/dev/null
cli walkthrough step "$W" src/auth.ts:26-29 -m "Reject expired sessions.

The token carried \`expires\` but nothing read it. Expiry is checked after the MAC, so an attacker learns nothing from a forged token." >/dev/null
cli walkthrough step "$W" src/config.ts:2-6 -m "Fail fast when the secret is missing.

The \`dev-secret\` fallback meant a misconfigured deploy signed tokens anyone could forge." >/dev/null
A=$(cli annotate add src/auth.ts:22-23 --severity warning -m "The length check leaks the MAC length, which is public (64 hex chars), so this is fine. Worth a comment so nobody removes it." --json | python3 -c 'import json,sys; d=json.load(sys.stdin); print(d.get("annotationId") or d.get("id"))')
REVIEWAL_AGENT='' cli --human annotate reply "$A" -m "Is the early return on length a real timing risk?" >/dev/null
cli annotate reply "$A" -m "No. Both buffers come from hex strings whose length is fixed by the hash: a mismatch only happens for malformed tokens, and rejecting those early reveals nothing secret.

\`\`\`ts
if (a.length !== b.length) return null; // malformed, not secret
\`\`\`" >/dev/null
REVIEWAL_AGENT=codex REVIEWAL_MODEL=gpt-5.1-codex cli annotate add test/auth.test.ts:10-13 --severity suggestion -m "Add a test for a tampered MAC as well: flip one hex digit and expect \`null\`." >/dev/null
REVIEWAL_AGENT=copilot-cli REVIEWAL_MODEL='' cli annotate add src/config.ts:4 --severity blocker -m "Tests set no \`SESSION_SECRET\`, so \`npm test\` now throws on import." >/dev/null
echo "// wip" >> src/util/time.ts
cli annotate list
