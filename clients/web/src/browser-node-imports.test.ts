import { existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { builtinModules } from 'node:module';
import { tmpdir } from 'node:os';
import { dirname, relative, resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import { defined } from './test-defined';

/**
 * HS2-Y9QYFC: `tsconfig.json` gives every module both the `node` and `vite/client` types, so the
 * compiler cannot keep Node-only code out of the browser bundle. This policy walks the value-import
 * graph from every browser entry (the page, the UX demo, the screen saver and the change-stream
 * workers they start) and fails when it reaches a Node built-in or a Node-only package.
 */
const BROWSER_ENTRIES = ['src/main.tsx', 'src/ux-demo/main.tsx', 'src/standby-saver/main.tsx'] as const;

/** Packages that only run in Node: the bridge's servers, build and test tooling. */
const NODE_ONLY_PACKAGES = [
  'ws',
  '@hono/node-server',
  '@hono/vite-dev-server',
  '@playwright/test',
  'playwright',
  'esbuild',
  'jsdom',
  'typescript',
  'vite',
  'vitest',
];

const builtins = new Set(builtinModules.map((name) => name.replace(/^node:/u, '')));

function isNodeOnly(specifier: string): boolean {
  if (specifier.startsWith('node:')) return true;
  const [scopeOrName, scopedName] = specifier.split('/');
  const name = defined(scopeOrName).startsWith('@') ? `${scopeOrName}/${scopedName}` : scopeOrName;
  return builtins.has(defined(name)) || NODE_ONLY_PACKAGES.includes(defined(name));
}

// Static imports and re-exports at line start (`import type` / `export type` are erased), dynamic
// `import('x')`, and worker modules started as `new URL('./x.ts', import.meta.url)`.
const EDGE_PATTERN =
  /^\s*(?:import|export)\s+(?!type\b)([^'";]*?\sfrom\s+)?['"]([^'"]+)['"]|\bimport\(\s*['"]([^'"]+)['"]\s*\)|\bnew\s+URL\(\s*['"](\.[^'"]+)['"]\s*,\s*import\.meta\.url\s*\)/gmu;
const EXTENSIONS = ['', '.ts', '.tsx', '.mjs', '.js', '/index.ts', '/index.tsx'];

/** `import { type A, type B } from 'x'` names only types, so it is erased like `import type`. */
function onlyTypes(clause: string | undefined): boolean {
  const named = clause?.match(/^\s*\{([^}]*)\}\s+from\s+$/u)?.[1];
  if (named === undefined) return false;
  const members = named
    .split(',')
    .map((member) => member.trim())
    .filter(Boolean);
  return members.length > 0 && members.every((member) => member.startsWith('type '));
}

function resolveSource(from: string, specifier: string): string | undefined {
  const base = resolve(dirname(from), specifier);
  return EXTENSIONS.map((extension) => `${base}${extension}`).find(
    (candidate) => existsSync(candidate) && statSync(candidate).isFile(),
  );
}

/**
 * Every Node-only import reachable from `entries` (relative to `root`), each as
 * `specifier <- importing file <- … <- entry` with paths relative to `root`, sorted.
 */
function nodeOnlyImportChains(root: string, entries: readonly string[]): string[] {
  const parents = new Map<string, string | undefined>();
  const queue: string[] = [];
  for (const entry of entries) {
    const file = resolve(root, entry);
    if (!existsSync(file)) throw new Error(`missing browser entry ${entry}`);
    parents.set(file, undefined);
    queue.push(file);
  }
  const chains = new Set<string>();
  for (let file = queue.shift(); file !== undefined; file = queue.shift()) {
    if (!/\.(?:[cm]?[jt]sx?)$/u.test(file)) continue;
    for (const match of readFileSync(file, 'utf8').matchAll(EDGE_PATTERN)) {
      const [, clause, staticSpecifier, lazySpecifier, workerSpecifier] = match as (string | undefined)[];
      const specifier = staticSpecifier ?? lazySpecifier ?? workerSpecifier ?? '';
      if (staticSpecifier !== undefined && onlyTypes(clause)) continue;
      if (specifier.startsWith('.')) {
        const target = resolveSource(file, specifier);
        if (target && !parents.has(target)) {
          parents.set(target, file);
          queue.push(target);
        }
      } else if (isNodeOnly(specifier)) {
        const chain = [specifier];
        for (let link: string | undefined = file; link; link = parents.get(link)) chain.push(relative(root, link));
        chains.add(chain.join(' <- '));
      }
    }
  }
  return [...chains].sort();
}

describe('browser modules never reach Node-only imports (HS2-Y9QYFC)', () => {
  it('hs2_y9qyfc_browser_graph_reaches_no_node_only_import', () => {
    const root = resolve(new URL('..', import.meta.url).pathname);
    // No allowlist: a browser module that needs Node work calls the bridge instead.
    expect(nodeOnlyImportChains(root, BROWSER_ENTRIES)).toEqual([]);
  });

  it('hs2_y9qyfc_detector_follows_value_imports_lazy_imports_and_workers', () => {
    const root = mkdtempSync(resolve(tmpdir(), 'hs2-y9qyfc-'));
    const write = (name: string, source: string) => {
      writeFileSync(resolve(root, name), source);
    };
    try {
      write(
        'entry.ts',
        [
          "import type { Server } from 'node:http';",
          "import { type Socket } from 'node:net';",
          "import { pure } from './pure';",
          "export { helper } from './helper.ts';",
          "const lazy = () => import('./lazy');",
          "new Worker(new URL('./worker.ts', import.meta.url));",
          '',
        ].join('\n'),
      );
      write('pure.ts', "import {\n  readFileSync,\n} from 'node:fs';\nexport const pure = 1;\n");
      write('helper.ts', "import { WebSocketServer } from 'ws';\nexport const helper = 2;\n");
      write('lazy.ts', "import { spawn } from 'child_process';\nexport default spawn;\n");
      write('worker.ts', "import '@hono/node-server/serve-static';\nimport 'hono';\nimport 'kerfjs';\n");
      expect(nodeOnlyImportChains(root, ['entry.ts'])).toEqual([
        '@hono/node-server/serve-static <- worker.ts <- entry.ts',
        'child_process <- lazy.ts <- entry.ts',
        'node:fs <- pure.ts <- entry.ts',
        'ws <- helper.ts <- entry.ts',
      ]);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});
