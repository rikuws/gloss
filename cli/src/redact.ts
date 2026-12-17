/**
 * Secret redaction. Applied to every piece of free text and code snapshot before it is written
 * to the event log or notes, and again before anything is exported to GitHub.
 */
const SECRET_NAME = '[A-Za-z0-9_]*(?:secret|passwd|password|api[_-]?key|access[_-]?key|auth[_-]?token|private[_-]?key)[A-Za-z0-9_]*';

const RULES: { name: string; re: RegExp }[] = [
  { name: 'private-key', re: /-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)/g },
  { name: 'github-token', re: /\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{22,})\b/g },
  { name: 'anthropic-key', re: /\bsk-ant-[A-Za-z0-9_-]{20,}/g },
  { name: 'openai-key', re: /\bsk-(?:proj-)?[A-Za-z0-9_-]{20,}/g },
  { name: 'aws-access-key', re: /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/g },
  { name: 'slack-token', re: /\bxox[abposr]-[A-Za-z0-9-]{10,}/g },
  { name: 'google-api-key', re: /\bAIza[0-9A-Za-z_-]{35}\b/g },
  { name: 'jwt', re: /\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/g },
  { name: 'bearer', re: /\b(Bearer|token)\s+[A-Za-z0-9._~+/-]{20,}=*/gi },
  // key = "value" (quoted) or key = tokenlike123 (unquoted, contains a digit) for secret-ish names.
  { name: 'assignment', re: new RegExp(`\\b(${SECRET_NAME})(\\s*[:=]\\s*)(["'])([^\\s"']{8,})\\3`, 'gi') },
  { name: 'assignment', re: new RegExp(`\\b(${SECRET_NAME})(\\s*[:=]\\s*)()(?=[A-Za-z0-9_+/=-]*\\d)([A-Za-z0-9_+/=-]{12,})(?![A-Za-z0-9_(.])`, 'gi') },
  { name: 'url-credentials', re: /\b([a-z][a-z0-9+.-]*:\/\/)[^\s/:@]+:[^\s/@]+@/gi },
];

export const REDACTED = '[REDACTED]';

/** Cheap pre-check: every rule needs one of these substrings, so most lines skip the regexes entirely. */
const TRIGGER = /gh[pousr]_|github_pat_|sk-|AKIA|ASIA|xox|AIza|eyJ|bearer|token|secret|passw|api.?key|access.?key|private.?key|:\/\/|-----BEGIN/i;

export function redact(text: string): string {
  if (!TRIGGER.test(text)) return text;
  let out = text;
  for (const { name, re } of RULES) {
    out = out.replace(re, (...m: string[]) => {
      if (name === 'bearer') return `${m[1]} ${REDACTED}`;
      if (name === 'assignment') return `${m[1]}${m[2]}${m[3]}${REDACTED}${m[3]}`;
      if (name === 'url-credentials') return `${m[1]}${REDACTED}@`;
      return REDACTED;
    });
  }
  return out;
}

const PEM_BEGIN = /-----BEGIN [A-Z ]*PRIVATE KEY-----/;
const PEM_END = /-----END [A-Z ]*PRIVATE KEY-----/;

/** Index of the last match of `re` in `text`, or -1. A fresh regex each call: no shared `lastIndex`. */
function lastIndexOf(text: string, re: RegExp): number {
  let last = -1;
  for (const m of text.matchAll(new RegExp(re.source, 'g'))) last = m.index;
  return last;
}

/** Whether `text` ends inside a private key block: its last BEGIN marker has no END after it. */
function leavesKeyOpen(text: string): boolean {
  const begin = lastIndexOf(text, PEM_BEGIN);
  return begin >= 0 && lastIndexOf(text, PEM_END) < begin;
}

/**
 * Redact a file's lines, one output line per input line. Unlike `redact` on each line alone, a
 * multi-line private key is redacted whole: every line between its BEGIN and END markers
 * becomes `[REDACTED]`, so no key material survives in a snapshot.
 */
export function redactLines(lines: readonly string[]): string[] {
  let inKey = false;
  return lines.map((line) => {
    if (!inKey) {
      inKey = leavesKeyOpen(line);
      return redact(line);
    }
    const end = PEM_END.exec(line);
    if (!end) return REDACTED;
    const rest = line.slice(end.index + end[0].length);
    inKey = leavesKeyOpen(rest);
    return REDACTED + redact(rest);
  });
}

export function containsSecret(text: string): boolean {
  return redact(text) !== text;
}
