// Coverage-mode replacement for `@playwright/test` (HS2-FPXSD0). `tsconfig.browser-coverage.json`
// maps that specifier here only when HOTSHEET_BROWSER_COVERAGE=1, so every spec and helper shares
// one extended `test` without editing their imports. This file is JavaScript on purpose: Playwright
// applies tsconfig path mapping to TypeScript importers only, so the import below still resolves
// to the real package.
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import v8Coverage from '@bcoe/v8-coverage';
import { test as base } from '@playwright/test';

import { browserCoverageDirectory, compactPageCoverage } from './browser-coverage.mjs';

export * from '@playwright/test';

const packageRoot = fileURLToPath(new URL('..', import.meta.url));

/**
 * One worker's coverage: raw V8 merged in memory, written once at worker teardown.
 *
 * @param {number} workerIndex
 */
function createCollector(workerIndex) {
  const directory = browserCoverageDirectory(process.env, packageRoot);
  const sourcesDirectory = join(directory, 'sources');
  mkdirSync(sourcesDirectory, { recursive: true });
  /** @type {{ result: any[] }} */
  let merged = { result: [] };
  /** @type {Set<string>} */
  const writtenSources = new Set();
  /** @type {Map<import('@playwright/test').Page, Promise<boolean>>} */
  const started = new Map();
  /** @type {Set<import('@playwright/test').BrowserContext>} */
  const contexts = new Set();
  const stats = { pages: 0, collected: 0, lost: 0 };

  /** @param {import('@playwright/test').Page} page */
  const startPage = (page) => {
    let pending = started.get(page);
    if (pending) return pending;
    stats.pages += 1;
    pending = page.coverage.startJSCoverage({ resetOnNavigation: false, reportAnonymousScripts: false }).then(
      () => true,
      () => false,
    );
    started.set(page, pending);
    // A page the test closes reports before it goes; afterwards its counters are gone.
    const close = page.close.bind(page);
    page.close = async (...args) => {
      await collectPage(page);
      return close(...args);
    };
    return pending;
  };

  /** @param {import('@playwright/test').Page} page */
  const collectPage = async (page) => {
    const pending = started.get(page);
    if (!pending) return;
    started.delete(page);
    if (!(await pending)) {
      stats.lost += 1;
      return;
    }
    let entries;
    try {
      entries = await page.coverage.stopJSCoverage();
    } catch {
      stats.lost += 1;
      return;
    }
    stats.collected += 1;
    const { result, sources } = compactPageCoverage(entries);
    for (const [hash, source] of sources) {
      if (writtenSources.has(hash)) continue;
      writtenSources.add(hash);
      try {
        writeFileSync(join(sourcesDirectory, `${hash}.js`), source, { flag: 'wx' });
      } catch (error) {
        if (/** @type {NodeJS.ErrnoException} */ (error).code !== 'EEXIST') throw error;
      }
    }
    if (result.length > 0) merged = v8Coverage.mergeProcessCovs([merged, { result }]);
  };

  /** @param {import('@playwright/test').BrowserContext} context */
  const trackContext = (context) => {
    if (contexts.has(context)) return;
    contexts.add(context);
    context.on('page', (page) => void startPage(page));
    for (const page of context.pages()) void startPage(page);
    const close = context.close.bind(context);
    context.close = async (...args) => {
      await collectContext(context);
      contexts.delete(context);
      return close(...args);
    };
  };

  /** @param {import('@playwright/test').BrowserContext} context */
  const collectContext = async (context) => {
    for (const page of context.pages()) await collectPage(page);
  };

  return {
    startPage,
    trackContext,
    collectContext,
    async collectOpen() {
      for (const context of contexts) await collectContext(context);
    },
    write() {
      const file = join(directory, `worker-${process.pid}-${workerIndex}.json`);
      writeFileSync(file, JSON.stringify({ stats, result: merged.result }));
    },
  };
}

export const test = base.extend({
  browserCoverage: [
    async ({ browser, browserName }, use, workerInfo) => {
      if (browserName !== 'chromium') {
        await use(undefined);
        return;
      }
      const collector = createCollector(workerInfo.workerIndex);
      const newContext = browser.newContext.bind(browser);
      browser.newContext = async (...args) => {
        const context = await newContext(...args);
        collector.trackContext(context);
        return context;
      };
      await use(collector);
      browser.newContext = newContext;
      collector.write();
    },
    { scope: 'worker', auto: true },
  ],
  // Contexts and pages the test leaves open report when it ends, before Playwright closes them.
  browserCoverageTestEnd: [
    async ({ browserCoverage }, use) => {
      await use(undefined);
      await browserCoverage?.collectOpen();
    },
    { auto: true },
  ],
  context: async ({ context, browserCoverage }, use) => {
    browserCoverage?.trackContext(context);
    await use(context);
    await browserCoverage?.collectContext(context);
  },
  page: async ({ page, browserCoverage }, use) => {
    // Started before the test navigates, so the default page counts its first load.
    await browserCoverage?.startPage(page);
    await use(page);
  },
});

export default test;
