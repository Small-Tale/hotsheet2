import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, matchesGlob } from 'node:path';
import { fileURLToPath } from 'node:url';

import { transformWithEsbuild } from 'vite';
import { afterEach, describe, expect, it } from 'vitest';

import {
  browserCoverageDirectory,
  browserCoverageEnabled,
  compactPageCoverage,
  coverageKey,
  formatCoverageSummary,
  inlineSourceMap,
  inventorySources,
  isWebCoverageSource,
  moduleSourcePath,
  parseCoverageKey,
  posixLcovSourcePaths,
  sourceHash,
  WEB_COVERAGE_EXCLUDE,
  WEB_COVERAGE_INCLUDE,
} from './browser-coverage.mjs';
import { browserCoverageReport, parseReportArgs } from './browser-coverage-report.mjs';

const packageRoot = fileURLToPath(new URL('..', import.meta.url));
const temporary = [];
afterEach(() => {
  for (const directory of temporary.splice(0)) rmSync(directory, { recursive: true, force: true });
});
const tempDirectory = () => {
  const directory = mkdtempSync(join(tmpdir(), 'hotsheet-browser-coverage-test-'));
  temporary.push(directory);
  return directory;
};

describe('browser coverage helpers (HS2-FPXSD0)', () => {
  it('is on only for HOTSHEET_BROWSER_COVERAGE=1', () => {
    expect(browserCoverageEnabled({})).toBe(false);
    expect(browserCoverageEnabled({ HOTSHEET_BROWSER_COVERAGE: '0' })).toBe(false);
    expect(browserCoverageEnabled({ HOTSHEET_BROWSER_COVERAGE: 'true' })).toBe(false);
    expect(browserCoverageEnabled({ HOTSHEET_BROWSER_COVERAGE: '1' })).toBe(true);
  });

  it('writes under target/ unless a non-blank directory is named', () => {
    expect(browserCoverageDirectory({}, '/pkg')).toBe(join('/pkg', 'target', 'browser-coverage'));
    expect(browserCoverageDirectory({ HOTSHEET_BROWSER_COVERAGE_DIR: '  ' }, '/pkg')).toBe(
      join('/pkg', 'target', 'browser-coverage'),
    );
    expect(browserCoverageDirectory({ HOTSHEET_BROWSER_COVERAGE_DIR: '/shard-2' }, '/pkg')).toBe('/shard-2');
  });

  it('keeps the predicate and the Vitest include/exclude globs identical over every real file', () => {
    const files = inventorySources(packageRoot);
    expect(files.length).toBeGreaterThan(500);
    const candidates = [
      ...files,
      'src/ux-demo/demo.tsx',
      'src/types.d.ts',
      'src/a.test.ts',
      'src/b.spec.tsx',
      'src/c.dom.test.ts',
      'src/test-quarantine.ts',
      'src/style.css',
      'tests/providers.spec.ts',
      'scripts/browser-coverage.mjs',
    ];
    for (const path of candidates) {
      const globbed =
        WEB_COVERAGE_INCLUDE.some((pattern) => matchesGlob(path, pattern)) &&
        !WEB_COVERAGE_EXCLUDE.some((pattern) => matchesGlob(path, pattern));
      expect([path, isWebCoverageSource(path)]).toEqual([path, globbed]);
    }
  });

  it('maps Vite dev module URLs to inventoried sources only', () => {
    expect(moduleSourcePath('http://127.0.0.1:4175/src/api.ts')).toBe('src/api.ts');
    expect(moduleSourcePath('http://127.0.0.1:4175/src/app/runtime.tsx?t=123')).toBe('src/app/runtime.tsx');
    expect(moduleSourcePath('http://127.0.0.1:4175/src/a%20b.ts')).toBe('src/a b.ts');
    for (const url of [
      'http://127.0.0.1:4175/node_modules/.vite/deps/kerfjs.js',
      'http://127.0.0.1:4175/@vite/client',
      'http://127.0.0.1:4175/@fs/elsewhere/src/x.ts',
      'http://127.0.0.1:4175/assets/index-abc.js',
      'http://127.0.0.1:4175/src/ux-demo/catalog.tsx',
      'http://127.0.0.1:4175/src/x.test.ts',
      'http://127.0.0.1:4175/src/%E0%A4%A.ts',
      'file:///src/api.ts',
      '',
      'not a url',
    ])
      expect([url, moduleSourcePath(url)]).toEqual([url, undefined]);
  });

  it('round-trips merge keys, including paths with #', () => {
    const key = coverageKey('src/a#b.ts', 'abc');
    expect(parseCoverageKey(key)).toEqual({ path: 'src/a#b.ts', hash: 'abc' });
    expect(parseCoverageKey('no-hash')).toBeUndefined();
    expect(parseCoverageKey('#abc')).toBeUndefined();
  });

  it('keeps inventoried entries keyed by served-source version, one stored source per version', () => {
    const functions = [{ functionName: '', isBlockCoverage: true, ranges: [] }];
    const { result, sources } = compactPageCoverage([
      { url: 'http://127.0.0.1:1/src/api.ts', scriptId: '1', source: 'one', functions },
      { url: 'http://127.0.0.1:1/src/api.ts', scriptId: '2', source: 'two', functions },
      { url: 'http://127.0.0.1:1/src/api.ts', scriptId: '3', source: 'one', functions },
      { url: 'http://127.0.0.1:1/node_modules/x.js', scriptId: '4', source: 'dep', functions },
      { url: 'http://127.0.0.1:1/src/no-source.ts', scriptId: '5', functions },
    ]);
    expect(result.map((entry) => [entry.scriptId, entry.url])).toEqual([
      ['1', coverageKey('src/api.ts', sourceHash('one'))],
      ['2', coverageKey('src/api.ts', sourceHash('two'))],
      ['3', coverageKey('src/api.ts', sourceHash('one'))],
    ]);
    expect([...sources.values()].sort()).toEqual(['one', 'two']);
  });

  it('writes every LCOV source path with / on every platform (HS2-CZX826)', () => {
    const windows = [
      'TN:',
      'SF:src\\components\\app.tsx',
      'DA:1,1',
      'end_of_record',
      'TN:',
      'SF:src\\loaded.ts',
      '',
    ].join('\n');
    expect(posixLcovSourcePaths(windows)).toBe(
      ['TN:', 'SF:src/components/app.tsx', 'DA:1,1', 'end_of_record', 'TN:', 'SF:src/loaded.ts', ''].join('\n'),
    );
    // Only source lines change; a posix report is unchanged.
    expect(posixLcovSourcePaths('SF:src/a.ts\nFN:1,a\\b\n')).toBe('SF:src/a.ts\nFN:1,a\\b\n');
  });

  it('reads only a trailing base64 inline source map', () => {
    const map = { version: 3, sources: ['a.ts'], mappings: '' };
    const encoded = Buffer.from(JSON.stringify(map)).toString('base64');
    expect(inlineSourceMap(`x;\n//# sourceMappingURL=data:application/json;base64,${encoded}\n`)).toEqual(map);
    expect(inlineSourceMap(`x;\n//# sourceMappingURL=data:application/json;charset=utf-8;base64,${encoded}`)).toEqual(
      map,
    );
    expect(inlineSourceMap('x;\n//# sourceMappingURL=a.js.map')).toBeUndefined();
    expect(inlineSourceMap('x;\n//# sourceMappingURL=data:application/json;base64,bm90IGpzb24=')).toBeUndefined();
    expect(inlineSourceMap('x;')).toBeUndefined();
  });

  it('formats totals, counting an empty total as complete', () => {
    const value = (covered, total) => ({ covered, total, pct: 0 });
    expect(
      formatCoverageSummary({
        lines: value(1, 4),
        branches: value(0, 0),
        functions: value(2, 3),
        statements: value(3, 3),
      }),
    ).toBe('lines 1/4 (25.00%), branches 0/0 (100.00%), functions 2/3 (66.67%), statements 3/3 (100.00%)');
  });
});

describe('browser coverage report (HS2-FPXSD0)', () => {
  it('merges workers, remaps served modules to TypeScript lines and adds unloaded sources at zero', async () => {
    const root = tempDirectory();
    mkdirSync(join(root, 'src'));
    const loadedSource = [
      'export function used(value: number): number {',
      '  return value + 1;',
      '}',
      'export function unused(value: number): number {',
      '  return value - 1;',
      '}',
      'used(1);',
      '',
    ].join('\n');
    writeFileSync(join(root, 'src', 'loaded.ts'), loadedSource);
    writeFileSync(join(root, 'src', 'unloaded.ts'), 'export const never = (): number => 2;\n');
    const served = await transformWithEsbuild(loadedSource, join(root, 'src', 'loaded.ts'), { sourcemap: true });
    const code = `${served.code}//# sourceMappingURL=data:application/json;base64,${Buffer.from(JSON.stringify(served.map)).toString('base64')}\n`;
    const hash = sourceHash(code);
    const range = (name, count) => {
      const start = code.indexOf(`function ${name}`);
      return { startOffset: start, endOffset: code.indexOf('}', start) + 1, count };
    };
    const raw = join(root, 'raw');
    mkdirSync(join(raw, 'sources'), { recursive: true });
    writeFileSync(join(raw, 'sources', `${hash}.js`), code);
    const worker = (index, usedCount) =>
      writeFileSync(
        join(raw, `worker-1-${index}.json`),
        JSON.stringify({
          stats: { pages: 1, collected: 1, lost: 0 },
          result: [
            {
              scriptId: '1',
              url: coverageKey('src/loaded.ts', hash),
              functions: [
                {
                  functionName: '',
                  isBlockCoverage: true,
                  ranges: [{ startOffset: 0, endOffset: code.length, count: 1 }],
                },
                { functionName: 'used', isBlockCoverage: true, ranges: [range('used', usedCount)] },
                { functionName: 'unused', isBlockCoverage: true, ranges: [range('unused', 0)] },
              ],
            },
          ],
        }),
      );
    worker(0, 1);
    worker(1, 2);
    const out = join(root, 'report');
    const { stats, files } = await browserCoverageReport({
      directories: [raw, join(root, 'missing-shard')],
      out,
      packageRoot: root,
      inventory: ['src/loaded.ts', 'src/unloaded.ts'],
    });
    expect(stats).toMatchObject({ workers: 2, pages: 2, collected: 2, modules: 1, failed: 0 });
    expect(files).toBe(2);
    const lcov = readFileSync(join(out, 'lcov.info'), 'utf8');
    const record = (path) =>
      lcov.slice(lcov.indexOf(`SF:${path}`), lcov.indexOf('end_of_record', lcov.indexOf(`SF:${path}`)));
    // Package-relative `/` paths on every platform (HS2-CZX826); the merged `used` body ran three
    // times, `unused` never.
    expect(lcov.match(/^SF:.*$/gmu)).toEqual(['SF:src/loaded.ts', 'SF:src/unloaded.ts']);
    expect(record('src/loaded.ts')).toContain('DA:2,3');
    expect(record('src/loaded.ts')).toContain('DA:5,0');
    expect(record('src/loaded.ts')).toContain('FNDA:0,unused');
    expect(record('src/unloaded.ts')).toMatch(/LH:0\n/u);
    expect(lcov).not.toContain(root);
  });

  it('counts a module whose served source is missing as not converted', async () => {
    const root = tempDirectory();
    mkdirSync(join(root, 'raw'), { recursive: true });
    writeFileSync(
      join(root, 'raw', 'worker-1-0.json'),
      JSON.stringify({ result: [{ scriptId: '1', url: coverageKey('src/gone.ts', 'feed'), functions: [] }] }),
    );
    const { stats, files } = await browserCoverageReport({
      directories: [join(root, 'raw')],
      out: join(root, 'report'),
      packageRoot: root,
      inventory: [],
    });
    expect(stats).toMatchObject({ workers: 1, modules: 0, failed: 1 });
    expect(files).toBe(0);
  });

  it('parses repeated shard directories and an output directory', () => {
    const options = parseReportArgs(['--dir', 'a', '--dir', 'b', '--out', 'c']);
    expect(options.directories).toHaveLength(2);
    expect(options.out.endsWith('c')).toBe(true);
    expect(parseReportArgs([]).out.endsWith(join('browser-coverage', 'report'))).toBe(true);
    expect(() => parseReportArgs(['--dir'])).toThrow(/needs a directory/);
    expect(() => parseReportArgs(['--dir', '--out', 'x'])).toThrow(/needs a directory/);
    expect(() => parseReportArgs(['--shard'])).toThrow(/Unknown argument/);
  });
});

describe('browser coverage wiring (HS2-FPXSD0)', () => {
  it('maps @playwright/test to the collecting fixture only through the coverage tsconfig', () => {
    const tsconfig = JSON.parse(readFileSync(join(packageRoot, 'tsconfig.browser-coverage.json'), 'utf8'));
    expect(tsconfig.compilerOptions.paths).toEqual({
      '@playwright/test': ['./scripts/browser-coverage-fixture.mjs'],
    });
    expect(JSON.parse(readFileSync(join(packageRoot, 'tsconfig.json'), 'utf8')).compilerOptions.paths).toBeUndefined();
    const config = readFileSync(join(packageRoot, 'playwright.config.ts'), 'utf8');
    expect(config).toContain(
      "...(browserCoverageEnabled(process.env) ? { tsconfig: './tsconfig.browser-coverage.json' } : {})",
    );
  });
});
