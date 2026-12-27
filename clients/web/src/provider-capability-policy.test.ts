import { readdirSync, readFileSync } from 'node:fs';
import { extname, join, relative, resolve, sep } from 'node:path';

import { describe, expect, it } from 'vitest';

/**
 * HS2-Y8GQEW: client behavior that depends on what a ticket source can do comes from its descriptor
 * capabilities (`native_store`, `write_behind`), never from comparing the provider id to `git` or `jira`.
 * `new-ticket-source.ts` fills `native_store` for a remote server older than HS2-ADTBCY through a named
 * constant. GitHub-only features (setup, issue numbers, queue observation, managed sign-in identity) stay
 * named on purpose and are outside this rule.
 *
 * The allowlist holds records that carry no descriptor capabilities, so the id is all there is. It is exact.
 */
const SRC = resolve(import.meta.dirname);
const ALLOWED: Readonly<Record<string, string>> = {
  // `addCheckoutSource` links a connection the person just chose; linking a Git store is a host action.
  'api.ts': 'a new connection record, before any descriptor exists',
  // `GET /repository-size` entries name their provider and carry no capabilities.
  'components/repository-size.tsx': 'repository-size entries have no descriptor',
};
const COMPARISON = /\bprovider\s*[!=]==?\s*['"](?:git|jira)['"]|['"](?:git|jira)['"]\s*[!=]==?\s*[\w.?]*provider\b/;

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === 'ux-demo' ? [] : sources(path);
    const ext = extname(entry.name);
    return (ext === '.ts' || ext === '.tsx') && !/\.test\.tsx?$/.test(entry.name) ? [path] : [];
  });
}

function providerIdComparisons(text: string): number[] {
  return text
    .split('\n')
    .flatMap((line, index) => (!line.trimStart().startsWith('//') && COMPARISON.test(line) ? [index + 1] : []));
}

describe('HS2-Y8GQEW provider capabilities, not provider ids', () => {
  it('finds no git or jira provider-id comparison outside the legacy normalization', () => {
    const violations = sources(SRC).flatMap((file) => {
      const name = relative(SRC, file).split(sep).join('/');
      if (Object.hasOwn(ALLOWED, name)) return [];
      return providerIdComparisons(readFileSync(file, 'utf8')).map((line) => `${name}:${line}`);
    });
    expect(violations).toEqual([]);
  });

  it('keeps every allowlisted exception real', () => {
    for (const name of Object.keys(ALLOWED))
      expect(providerIdComparisons(readFileSync(join(SRC, name), 'utf8')).length, name).toBe(1);
  });

  it('catches each comparison form', () => {
    expect(
      providerIdComparisons(
        [
          "source.provider === 'git'",
          'item.provider !== "jira"',
          "'git' === source.provider",
          "// source.provider === 'git' in a comment",
          "account.provider === 'github'",
        ].join('\n'),
      ),
    ).toEqual([1, 2, 3]);
  });
});
