import { readdirSync, readFileSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

/**
 * HS2-JP6SE3 policy: kerfjs serializes a boolean attribute value `true` as an empty attribute
 * (`aria-pressed=""`) and omits `false`, so a raw boolean on an ARIA state attribute never reaches
 * assistive technology. Each state attribute's JSX expression renders a string — `String(flag)`, a
 * `'true'`/`'false'` ternary, or another token such as `'page'`.
 */
const SRC = resolve(__dirname, '..');
const STATE_ATTRIBUTE =
  /aria-(?:pressed|expanded|checked|selected|hidden|disabled|busy|invalid|modal|required|readonly|current|atomic|multiline|multiselectable)=\{/gu;

/** Every shipped `.tsx` module, demos included: a demo renders production markup as well. */
function sources(dir: string = SRC): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return sources(path);
    return entry.name.endsWith('.tsx') && !entry.name.includes('.test.') ? [path] : [];
  });
}

/** The balanced `{...}` JSX expression body that starts at `start` (just past the `{`). */
function expressionAt(source: string, start: number): string {
  let depth = 1,
    index = start;
  while (depth > 0 && index < source.length) {
    if (source[index] === '{') depth += 1;
    else if (source[index] === '}') depth -= 1;
    index += 1;
  }
  return source.slice(start, index - 1);
}

describe('ARIA state attribute policy (HS2-JP6SE3)', () => {
  it('renders every ARIA state attribute from a string, never a raw boolean', () => {
    const offenders: string[] = [];
    for (const file of sources()) {
      const source = readFileSync(file, 'utf8');
      for (const match of source.matchAll(STATE_ATTRIBUTE)) {
        const expression = expressionAt(source, match.index + match[0].length);
        if (!/String\(|['"`]/u.test(expression)) {
          offenders.push(`${relative(SRC, file)}: ${match[0]}${expression.replace(/\s+/gu, ' ')}}`);
        }
      }
    }
    expect(offenders).toEqual([]);
  });
});
