// Merge Playwright browser coverage into package-relative LCOV (HS2-FPXSD0).
//
//   node scripts/browser-coverage-report.mjs [--dir <raw dir>]... [--out <report dir>]
//
// Each `--dir` holds `worker-*.json` files and a `sources/` directory written by
// `browser-coverage-fixture.mjs` (one per CI shard, or the default `target/browser-coverage`).
// Raw V8 coverage from every worker merges first, so each served module version converts to
// Istanbul once. Inventoried sources no browser loaded join as zero-hit files, matching the web
// unit report's denominator (HS2-YW8E2F).
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import v8Coverage from '@bcoe/v8-coverage';
import astV8ToIstanbul from 'ast-v8-to-istanbul';
import libCoverage from 'istanbul-lib-coverage';
import libReport from 'istanbul-lib-report';
import reports from 'istanbul-reports';
import { parseAstAsync, transformWithEsbuild } from 'vite';

import {
  browserCoverageDirectory,
  formatCoverageSummary,
  inlineSourceMap,
  inventorySources,
  parseCoverageKey,
  posixLcovSourcePaths,
} from './browser-coverage.mjs';

const PACKAGE_ROOT = fileURLToPath(new URL('..', import.meta.url));

/**
 * Vite's dev transform prepends `import.meta.env = …` to modules that read it; that generated
 * statement maps to no original line, so drop it rather than count it.
 *
 * @param {any} node
 * @param {string} type
 */
function ignoreGenerated(node, type) {
  return (
    type === 'statement' &&
    node.type === 'ExpressionStatement' &&
    node.expression.type === 'AssignmentExpression' &&
    node.expression.left.type === 'MemberExpression' &&
    node.expression.left.object.type === 'MetaProperty' &&
    node.expression.left.property.type === 'Identifier' &&
    node.expression.left.property.name === 'env'
  );
}

/**
 * @param {string} code
 * @param {any} map
 * @param {string} packageRoot
 * @param {string} path package-relative source path
 * @param {any[]} functions
 */
async function convert(code, map, packageRoot, path, functions) {
  const url = pathToFileURL(join(packageRoot, path)).href;
  if (map) {
    map.sources = (map.sources ?? []).filter(Boolean).map((source) => new URL(source, url).href);
    if (map.sources.length === 0) map.sources.push(url);
  }
  return astV8ToIstanbul({
    code,
    sourceMap: map,
    ast: await parseAstAsync(code),
    coverage: { url, functions },
    wrapperLength: 0,
    ignoreNode: ignoreGenerated,
  });
}

/**
 * @param {{ directories: string[], out: string, packageRoot?: string, inventory?: string[] }} options
 */
export async function browserCoverageReport({
  directories,
  out,
  packageRoot = PACKAGE_ROOT,
  inventory = inventorySources(packageRoot),
}) {
  const stats = { workers: 0, pages: 0, collected: 0, lost: 0, modules: 0, failed: 0 };
  /** @type {Array<{ result: any[] }>} */
  const raw = [];
  /** @type {Map<string, string>} */
  const sourceFiles = new Map();
  for (const directory of directories) {
    if (!existsSync(directory)) continue;
    for (const name of readdirSync(directory).sort()) {
      if (!/^worker-.*\.json$/u.test(name)) continue;
      const worker = JSON.parse(readFileSync(join(directory, name), 'utf8'));
      stats.workers += 1;
      stats.pages += worker.stats?.pages ?? 0;
      stats.collected += worker.stats?.collected ?? 0;
      stats.lost += worker.stats?.lost ?? 0;
      raw.push({ result: worker.result ?? [] });
    }
    const sources = join(directory, 'sources');
    if (existsSync(sources))
      for (const name of readdirSync(sources)) sourceFiles.set(name.replace(/\.js$/u, ''), join(sources, name));
  }
  const merged = raw.length === 0 ? { result: [] } : v8Coverage.mergeProcessCovs(raw);
  const coverageMap = libCoverage.createCoverageMap({});
  for (const script of merged.result) {
    const key = parseCoverageKey(script.url);
    const file = key && sourceFiles.get(key.hash);
    if (!key || !file) {
      stats.failed += 1;
      continue;
    }
    const code = readFileSync(file, 'utf8');
    try {
      coverageMap.merge(await convert(code, inlineSourceMap(code), packageRoot, key.path, script.functions));
      stats.modules += 1;
    } catch {
      stats.failed += 1;
    }
  }
  const loaded = new Set(coverageMap.files());
  for (const path of inventory) {
    const absolute = join(packageRoot, path);
    if (loaded.has(absolute)) continue;
    const result = await transformWithEsbuild(readFileSync(absolute, 'utf8'), absolute, { sourcemap: true });
    coverageMap.merge(await convert(result.code, result.map, packageRoot, path, []));
  }
  mkdirSync(out, { recursive: true });
  const context = libReport.createContext({ dir: out, coverageMap, defaultSummarizer: 'flat' });
  reports.create('lcovonly', { projectRoot: packageRoot, file: 'lcov.info' }).execute(context);
  const lcov = join(out, 'lcov.info');
  writeFileSync(lcov, posixLcovSourcePaths(readFileSync(lcov, 'utf8')));
  reports.create('json-summary', { file: 'coverage-summary.json' }).execute(context);
  const summary = coverageMap.getCoverageSummary().toJSON();
  writeFileSync(
    join(out, 'browser-coverage-stats.json'),
    `${JSON.stringify({ ...stats, files: coverageMap.files().length }, null, 2)}\n`,
  );
  return { summary, stats, files: coverageMap.files().length };
}

/** @param {string[]} argv */
export function parseReportArgs(argv) {
  /** @type {string[]} */
  const directories = [];
  let out;
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    const value = argv[index + 1];
    if ((flag === '--dir' || flag === '--out') && (value === undefined || value.startsWith('--')))
      throw new Error(`${flag} needs a directory`);
    if (flag === '--dir') directories.push(resolve(/** @type {string} */ (value)));
    else if (flag === '--out') out = resolve(/** @type {string} */ (value));
    else throw new Error(`Unknown argument ${flag}`);
    index += 1;
  }
  const defaultDirectory = browserCoverageDirectory(process.env, PACKAGE_ROOT);
  return {
    directories: directories.length > 0 ? directories : [defaultDirectory],
    out: out ?? join(defaultDirectory, 'report'),
  };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const options = parseReportArgs(process.argv.slice(2));
  const { summary, stats, files } = await browserCoverageReport(options);
  console.log(
    `Browser coverage (Chromium, ${stats.workers} workers, ${stats.collected}/${stats.pages} pages, ${stats.modules} modules, ${files} files): ${formatCoverageSummary(summary)}`,
  );
  if (stats.lost > 0 || stats.failed > 0)
    console.log(`  ${stats.lost} pages closed before collection, ${stats.failed} modules not converted.`);
  console.log(`  LCOV: ${join(options.out, 'lcov.info')}`);
}
