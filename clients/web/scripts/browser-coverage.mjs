import { createHash } from 'node:crypto';
import { readdirSync } from 'node:fs';
import { join, relative, sep } from 'node:path';

/**
 * Opt-in browser coverage for the Playwright suite (HS2-FPXSD0).
 *
 * `HOTSHEET_BROWSER_COVERAGE=1` makes every Chromium page in a Playwright run collect precise V8
 * coverage of the Vite dev server's application modules. Each worker merges its pages' raw V8
 * coverage in memory and writes one file at worker teardown; `browser-coverage-report.mjs` converts
 * the merged result once per module to Istanbul and emits package-relative LCOV over the same
 * production inventory as the web unit coverage report (HS2-YW8E2F).
 *
 * WebKit has no precise coverage API (HS2-CAZVWA), so WebKit and Firefox runs record nothing.
 */

export const BROWSER_COVERAGE_ENV = 'HOTSHEET_BROWSER_COVERAGE';
export const BROWSER_COVERAGE_DIR_ENV = 'HOTSHEET_BROWSER_COVERAGE_DIR';

/**
 * The production web source inventory shared by the unit (Vitest) and browser (Playwright)
 * coverage reports, so both use one denominator (HS2-YW8E2F, HS2-FPXSD0).
 */
export const WEB_COVERAGE_INCLUDE = ['src/**/*.{ts,tsx}'];
export const WEB_COVERAGE_EXCLUDE = [
  'src/ux-demo/**',
  'src/**/*.d.ts',
  'src/**/*.test.{ts,tsx}',
  'src/**/*.spec.{ts,tsx}',
  'src/source-format-matchers.ts',
  'src/checkout-ticket-counts-fixture.ts',
  'src/test-native-ui-guard.ts',
  'src/test-project-root-guard.ts',
  'src/test-quarantine.ts',
];
const EXCLUDED_FILES = new Set(WEB_COVERAGE_EXCLUDE.filter((pattern) => !pattern.includes('*')));

/** @param {NodeJS.ProcessEnv} env */
export function browserCoverageEnabled(env) {
  return env[BROWSER_COVERAGE_ENV] === '1';
}

/**
 * @param {NodeJS.ProcessEnv} env
 * @param {string} packageRoot
 */
export function browserCoverageDirectory(env, packageRoot) {
  const explicit = env[BROWSER_COVERAGE_DIR_ENV]?.trim();
  return explicit ? explicit : join(packageRoot, 'target', 'browser-coverage');
}

/**
 * Whether a package-relative, `/`-separated path is in the production coverage inventory. Mirrors
 * WEB_COVERAGE_INCLUDE and WEB_COVERAGE_EXCLUDE; its unit test pins the two together.
 *
 * @param {string} path
 */
export function isWebCoverageSource(path) {
  if (!path.startsWith('src/') || !/\.tsx?$/u.test(path)) return false;
  if (path.startsWith('src/ux-demo/')) return false;
  if (/\.d\.ts$/u.test(path) || /\.(test|spec)\.tsx?$/u.test(path)) return false;
  return !EXCLUDED_FILES.has(path);
}

/**
 * The inventoried source path a Vite dev module URL serves, or undefined for dependencies, Vite
 * internals, `/@fs/` files outside the package, built bundles and non-HTTP scripts.
 *
 * @param {string} url
 */
export function moduleSourcePath(url) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    return undefined;
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return undefined;
  let path;
  try {
    path = decodeURIComponent(parsed.pathname).replace(/^\/+/u, '');
  } catch {
    return undefined;
  }
  if (path.split('/').includes('..')) return undefined;
  return isWebCoverageSource(path) ? path : undefined;
}

/** @param {string} source */
export function sourceHash(source) {
  return createHash('sha256').update(source).digest('hex').slice(0, 32);
}

/** The merge key of one served module version: two versions of a file never merge. */
export function coverageKey(/** @type {string} */ path, /** @type {string} */ hash) {
  return `${path}#${hash}`;
}

/**
 * LCOV whose `SF:` source paths are `/`-separated on every platform (HS2-CZX826). Istanbul's
 * lcovonly report writes each path with `path.relative`, which separates with `\` on Windows,
 * so a Windows report named `src\app.ts` where every other report and the inventory name
 * `src/app.ts`.
 *
 * @param {string} lcov
 */
export function posixLcovSourcePaths(lcov) {
  return lcov.replace(/^SF:(.*)$/gmu, (_line, /** @type {string} */ path) => `SF:${path.split('\\').join('/')}`);
}

/** @param {string} key */
export function parseCoverageKey(key) {
  const at = key.lastIndexOf('#');
  if (at <= 0) return undefined;
  return { path: key.slice(0, at), hash: key.slice(at + 1) };
}

/**
 * Keep only inventoried modules from Playwright's `stopJSCoverage()` entries, keyed by path and
 * served-source hash. Sources are returned separately so each version is stored once.
 *
 * @param {ReadonlyArray<{ url: string, scriptId: string, source?: string, functions: unknown[] }>} entries
 */
export function compactPageCoverage(entries) {
  /** @type {Array<{ scriptId: string, url: string, functions: unknown[] }>} */
  const result = [];
  /** @type {Map<string, string>} */
  const sources = new Map();
  for (const entry of entries) {
    const path = moduleSourcePath(entry.url);
    if (path === undefined || typeof entry.source !== 'string') continue;
    const hash = sourceHash(entry.source);
    sources.set(hash, entry.source);
    result.push({ scriptId: entry.scriptId, url: coverageKey(path, hash), functions: entry.functions });
  }
  return { result, sources };
}

const INLINE_MAP = /\/\/[#@] sourceMappingURL=data:application\/json(?:;charset=[^;,]+)?;base64,([A-Za-z0-9+/=]+)\s*$/u;

/**
 * The inline source map Vite appends to each served module, or undefined.
 *
 * @param {string} code
 */
export function inlineSourceMap(code) {
  const match = INLINE_MAP.exec(code);
  if (!match?.[1]) return undefined;
  try {
    return JSON.parse(Buffer.from(match[1], 'base64').toString('utf8'));
  } catch {
    return undefined;
  }
}

/**
 * Every inventoried production source under `src/`, package-relative and sorted.
 *
 * @param {string} packageRoot
 */
export function inventorySources(packageRoot) {
  /** @type {string[]} */
  const found = [];
  const walk = (/** @type {string} */ directory) => {
    for (const entry of readdirSync(directory, { withFileTypes: true })) {
      const absolute = join(directory, entry.name);
      if (entry.isDirectory()) walk(absolute);
      else if (entry.isFile()) {
        const path = relative(packageRoot, absolute).split(sep).join('/');
        if (isWebCoverageSource(path)) found.push(path);
      }
    }
  };
  walk(join(packageRoot, 'src'));
  return found.sort();
}

/**
 * Line, branch, function and statement percentages from an istanbul-lib-coverage summary.
 *
 * @param {{ lines: { pct: number, covered: number, total: number }, branches: { pct: number, covered: number, total: number }, functions: { pct: number, covered: number, total: number }, statements: { pct: number, covered: number, total: number } }} summary
 */
export function formatCoverageSummary(summary) {
  const part = (/** @type {string} */ name, /** @type {{ pct: number, covered: number, total: number }} */ value) =>
    `${name} ${value.covered}/${value.total} (${value.total === 0 ? '100.00' : ((100 * value.covered) / value.total).toFixed(2)}%)`;
  return [
    part('lines', summary.lines),
    part('branches', summary.branches),
    part('functions', summary.functions),
    part('statements', summary.statements),
  ].join(', ');
}
