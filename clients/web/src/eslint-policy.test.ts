import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join, relative, sep } from 'node:path';

import { ESLint } from 'eslint';
import ts from 'typescript';
import { beforeAll, describe, expect, it } from 'vitest';

import packageJson from '../package.json';
import { defined } from './test-defined';

function rawWebSocketLinesInRoutes(path: string, text: string): number[] {
  if (!text.includes('routeWebSocket')) return [];
  // HS2-3MM6RZ: this scan walks down the AST and supplies the source file for text and offsets.
  const file = ts.createSourceFile(path, text, {
    languageVersion: ts.ScriptTarget.Latest,
    jsDocParsingMode: ts.JSDocParsingMode.ParseNone,
  });
  const lines: number[] = [];
  const inspectRoute = (node: ts.Node) => {
    if (ts.isNewExpression(node) && node.expression.getText(file).endsWith('WebSocket'))
      lines.push(file.getLineAndCharacterOfPosition(node.getStart(file)).line + 1);
    ts.forEachChild(node, inspectRoute);
  };
  const findRoute = (node: ts.Node) => {
    if (
      ts.isCallExpression(node) &&
      ts.isPropertyAccessExpression(node.expression) &&
      node.expression.name.text === 'routeWebSocket'
    )
      inspectRoute(node);
    else ts.forEachChild(node, findRoute);
  };
  findRoute(file);
  return lines;
}

describe('web ESLint policy', () => {
  it('HS2-7KXGMC schedules the cold policy route before parallel unit work without dropping fast-suite coverage', () => {
    const config = readFileSync(new URL('../vitest.config.ts', import.meta.url), 'utf8');
    expect(config).toMatch(
      /name: 'eslint-policy',\s+include: \['src\/eslint-policy\.test\.ts'\],\s+sequence: \{ groupOrder: 0 \},/u,
    );
    expect(config).toContain("...BINARY_SUITES, 'src/eslint-policy.test.ts'");
    // HS2-3FQNGT adds one isolated jsdom pilot after the policy route.
    expect(config.match(/sequence: \{ groupOrder: 1 \}/g)).toHaveLength(3);
    expect(config).toContain("'src/**/*.dom.test.ts'");
    expect(config).toContain("name: 'dom-pilot'");
    expect(config).toContain("environment: 'jsdom'");
    expect(packageJson.scripts['test:unit:fast']).toContain('--project eslint-policy --project unit');
    expect(config).not.toMatch(/\bmaxWorkers\b/u);
  });

  it('HS2-JE4KY7 keeps in-process typed lint on the project service, never CI single-run programs', () => {
    // typescript-eslint infers a one-shot CLI run from CI=true and then builds whole tsconfig
    // programs. In this long-lived worker that took the typed proofs past the macOS runner's
    // 2 GB default heap (about 1.2 GB without CI=true, over 2 GB with it, both on Node 22).
    const config = readFileSync(new URL('../vitest.config.ts', import.meta.url), 'utf8');
    expect(config).toMatch(/name: 'eslint-policy',[^}]*\}[^}]*env: \{ TSESTREE_SINGLE_RUN: 'false' \}/u);
    expect(process.env.TSESTREE_SINGLE_RUN).toBe('false');
  });

  it('HS2-V94A8M never waits for networkidle in browser tests while the change long poll stays open', () => {
    // A live page always has a change poll in flight (HS2-AZ11V9), so `networkidle` never arrives.
    const tests = new URL('../tests/', import.meta.url);
    const offenders = readdirSync(tests)
      .filter((name) => name.endsWith('.ts'))
      .filter((name) =>
        /networkidle/.test(readFileSync(new URL(name, tests), 'utf8').replace(/^\s*(?:\/\/|\*).*$/gm, '')),
      );
    expect(offenders).toEqual([]);
  });

  it('HS2-FTQBKP settles browser-test motion through waitForSettledMotion, which sees shadow roots', () => {
    // `document.getAnimations()` misses the Web Awesome dialog fade-in inside the `wa-dialog` shadow
    // root (HS2-D7QM9D), so a capture settled on it can show a half-transparent dialog. Only these
    // sites read document animations on purpose: they seek or finish specific light-DOM motion.
    const intentional: Record<string, number> = {
      // Ticket list motion seeks and finishes row animations at exact times (HS2-Y3XGXD, HS2-W6WECJ).
      'providers.spec.ts': 2,
      'ticket-motion.spec.ts': 3,
      // Waits only for the Workbench rails' transform transitions.
      'settings-medium-width.spec.ts': 1,
    };
    const tests = new URL('../tests/', import.meta.url);
    const found = Object.fromEntries(
      readdirSync(tests)
        .filter((name) => name.endsWith('.ts'))
        .map(
          (name) =>
            [
              name,
              (
                readFileSync(new URL(name, tests), 'utf8')
                  .replace(/^\s*(?:\/\/|\*).*$/gm, '')
                  .match(/\bdocument\s*\.getAnimations\(/g) ?? []
              ).length,
            ] as const,
        )
        .filter(([, count]) => count > 0),
    );
    expect(found).toEqual(intentional);
  });

  it('HS2-6E87E4 proxies routed browser requests only through the shared idempotent-retry helper', () => {
    // A raw `route.fetch` on a reused keep-alive socket fails with ECONNRESET when the server closes
    // it idle (HS2-NWFZ7J); `proxyFetch` retries only GET and HEAD. HS2-QY232J moved the helper to
    // the types-only `tests/proxy-fetch.ts` and extended the scan to `src/` files that drive Playwright.
    const tests = join(import.meta.dirname, '../tests');
    const offenders: string[] = [];
    const scan = (directory: string, playwrightOnly: boolean) => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) scan(path, playwrightOnly);
        else if (/\.[cm]?[jt]sx?$/.test(entry.name) && path !== import.meta.filename) {
          const source = readFileSync(path, 'utf8').replace(/^\s*(?:\/\/|\*).*$/gm, '');
          if (playwrightOnly && !/from '(?:@playwright\/test|playwright(?:-core)?)'/.test(source)) continue;
          const calls = source.match(/\.fetch\(/g)?.length ?? 0;
          const allowed = path === join(tests, 'proxy-fetch.ts') ? 1 : 0;
          // `bridge.fetch(request)` is an APIRequestContext, not a routed request (HS2-ZMVQR4).
          const contexts = source.match(/\bbridge\.fetch\(/g)?.length ?? 0;
          if (calls - contexts !== allowed) offenders.push(relative(join(tests, '..'), path).split(sep).join('/'));
        }
      }
    };
    scan(tests, false);
    scan(import.meta.dirname, true);
    expect(offenders).toEqual([]);
    const helper = readFileSync(join(tests, 'proxy-fetch.ts'), 'utf8');
    expect(helper).toMatch(/const idempotent = method === 'GET' \|\| method === 'HEAD';/);
    // Types only, so `src/` tests can import it without pulling in the real-server fixture.
    expect(helper.match(/^import .*$/gm)).toEqual(["import type { APIResponse, Route } from '@playwright/test';"]);
    expect(readFileSync(join(tests, 'real-ticket-server.ts'), 'utf8')).toContain(
      "export { proxyFetch } from './proxy-fetch.ts';",
    );
  });

  it('HS2-QY232J and HS2-65YBWK remove proxy routes before stopping the real server they target', () => {
    // A page still routing to a stopped server proxies its next poll to a closed port, and the
    // route handler's rejection fails the test. `stop(page)` unroutes first.
    const tests = join(import.meta.dirname, '../tests');
    const fixture = readFileSync(join(tests, 'real-ticket-server.ts'), 'utf8');
    const stop = fixture.indexOf('const stop = async (...proxies: RouteOwner[])');
    const unroute = fixture.indexOf("await proxy.unrouteAll({ behavior: 'ignoreErrors' })", stop);
    const closeUpstreams = fixture.indexOf('stoppedHosts.add(host)', stop);
    const stopChild = fixture.indexOf("child.kill('SIGTERM')", stop);
    expect(stop).toBeGreaterThanOrEqual(0);
    expect(unroute).toBeGreaterThan(stop);
    expect(closeUpstreams).toBeGreaterThan(unroute);
    expect(stopChild).toBeGreaterThan(closeUpstreams);
    const offenders: string[] = [];
    for (const name of readdirSync(tests).filter((entry) => entry.endsWith('.ts'))) {
      const source = readFileSync(join(tests, name), 'utf8');
      if (!source.includes('proxyFetch(')) continue;
      const lines = source.split('\n');
      lines.forEach((line, index) => {
        if (!/^\s*await \w+\.stop\(\);$/.test(line)) return;
        // A bare stop is fine once the routes are gone or the page's context or browser is closed.
        const before = lines.slice(Math.max(0, index - 4), index).join('\n');
        if (!/unrouteAll\(|\.close\(\)/.test(before)) offenders.push(`${name}:${String(index + 1)}`);
      });
    }
    expect(offenders).toEqual([]);
  });

  // HS2-3MM6RZ: the full-tree scan took 9.1 s at peak Mac load even without parent links.
  it('HS2-N8FTCK opens routeWebSocket upstreams only through the error-listening, stop-aware helper', () => {
    // `unrouteAll` leaves WebSocket routes installed, so after `stop()` a reconnecting page still
    // reaches the handler. A raw upstream socket opened there dials the stopped server, and without
    // an `error` listener its ECONNREFUSED is unhandled (HS2-6TK3SB). `openUpstreamSocket` listens
    // for `error` and refuses a stopped server; a raw `new …WebSocket(` inside a handler is rejected.
    const tests = join(import.meta.dirname, '../tests');
    const offenders: string[] = [];
    const scan = (directory: string) => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) {
          scan(path);
          continue;
        }
        if (!/\.[cm]?[jt]sx?$/.test(entry.name)) continue;
        for (const line of rawWebSocketLinesInRoutes(path, readFileSync(path, 'utf8')))
          offenders.push(`${relative(tests, path).split(sep).join('/')}:${String(line)}`);
      }
    };
    scan(tests);
    expect(offenders).toEqual([]);
    const fixture = readFileSync(join(tests, 'real-ticket-server.ts'), 'utf8');
    const helper = fixture.slice(fixture.indexOf('export function openUpstreamSocket('));
    expect(helper).toMatch(/if \(stoppedHosts\.has\(host\)\) \{\n\s+closeRoute\(\);\n\s+return undefined;/);
    expect(helper).toContain("upstream.on('error', closeRoute);");
    expect(fixture).toMatch(/if \(host\) \{\n\s+stoppedHosts\.add\(host\);/);
  }, 20_000);

  it.each([
    ['whitespace', ' '],
    ['a comment', ' /* synthetic route */ '],
  ])('HS2-4X3317 checks raw sockets in a routeWebSocket call formatted with %s', (_label, separator) => {
    const text = [
      "void new WebSocket('ws://example.invalid');",
      `page.routeWebSocket${separator}('/synthetic', () => {`,
      '  void new WebSocketServer();',
      "  void new globalThis.WebSocket('ws://example.invalid');",
      '});',
    ].join('\n');
    expect(rawWebSocketLinesInRoutes('synthetic.ts', text)).toEqual([4]);
  });

  it('HS2-QY232J waits for the terminal drawer to finish opening before using New Drawer Item', () => {
    // New Drawer Item slides with the ~220 ms drawer-open transition; under load a click during it
    // timed out on an unstable element (HS2-S4FJ85). Wait for the shell's transition flag first.
    const tests = join(import.meta.dirname, '../tests');
    const offenders: string[] = [];
    for (const name of readdirSync(tests).filter((entry) => entry.endsWith('.ts'))) {
      const lines = readFileSync(join(tests, name), 'utf8').split('\n');
      lines.forEach((line, index) => {
        if (!line.includes("name: 'Show Terminal Drawer' }).click()")) return;
        for (const next of lines.slice(index + 1, index + 6)) {
          if (next.includes("'data-terminal-drawer-transitioning', 'false'")) return;
          if (next.includes("name: 'New Drawer Item' })")) {
            offenders.push(`${name}:${String(index + 1)}`);
            return;
          }
        }
      });
    }
    expect(offenders).toEqual([]);
  });

  it('HS2-7YN9VV routes app requests with appRequests instead of a catch-all glob', () => {
    // A `'**/*'` or `'**'` route sends each of the ~850 unbundled Vite module requests of a cold page
    // load through the test worker (HS2-15EYK1). Route `appRequests` from `tests/app-requests.ts`
    // instead. A handler that must see every request, for example to count or delay all of them,
    // goes in this allowlist as `'<file>': '<reason>'`.
    const allowed: Record<string, string> = {};
    const tests = join(import.meta.dirname, '../tests');
    const found: Record<string, number> = {};
    const scan = (directory: string) => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) scan(path);
        else if (/\.[cm]?[jt]sx?$/.test(entry.name)) {
          const source = readFileSync(path, 'utf8').replace(/^\s*(?:\/\/|\*).*$/gm, '');
          const count = source.match(/\.route\(\s*(['"`])\*\*(?:\/\*)?\1/g)?.length ?? 0;
          if (count > 0) found[relative(tests, path).split(sep).join('/')] = count;
        }
      }
    };
    scan(tests);
    expect(Object.keys(found).filter((file) => !(file in allowed))).toEqual([]);
    for (const [file, reason] of Object.entries(allowed)) {
      expect(found[file], `${file} no longer needs its catch-all allowlist entry`).toBeGreaterThan(0);
      expect(reason.trim()).not.toBe('');
    }
    const helper = readFileSync(join(tests, 'app-requests.ts'), 'utf8');
    expect(helper).toContain('export const appRequests = /^(?![a-z]+:');
  });

  it('HS2-3TWWWD bounds the type-aware ESLint heap so it does not depend on machine memory', () => {
    // Typed linting of the client peaks near 3.3 GB and needs about 2.5 GB of heap. Node's default
    // heap limit is derived from RAM, so the 7 GB macOS runner aborted at about 2 GB. Pin an explicit,
    // cross-platform bound on the one ESLint invocation.
    // HS2-9N8ZMD moved this invocation into the observed lint entrypoint. Its focused
    // tests check the ordered arguments and first-failure behavior; keep the heap
    // bound pinned here as a policy on the shipped helper.
    expect(packageJson.scripts['lint:web']).toBe('node scripts/lint-web-observations.mjs');
    const helper = readFileSync(new URL('../scripts/lint-web-observations.mjs', import.meta.url), 'utf8');
    expect(helper).toMatch(/id: 'web-lint:eslint',[\s\S]*?'--max-old-space-size=4096'/);
    expect(helper).toMatch(/id: 'web-lint:eslint',[\s\S]*?'node_modules\/eslint\/bin\/eslint\.js'/);
    expect(Object.values(packageJson.scripts).filter((script) => /\beslint(?:\.js)? \./.test(script))).toEqual([]);
  });

  it('HS2-TY5JHN bounds the type-aware Kerf UI doctor heap the same way', () => {
    // After HS2-3TWWWD the macOS runner's ESLint passed and the next type-aware step, the Kerf UI
    // doctor, aborted at the same RAM-derived ~2 GB default heap. Pin the same explicit bound.
    expect(packageJson.scripts['ui:doctor']).toBe(
      'node --max-old-space-size=4096 node_modules/@kerfjs/ui/doctor/cli.mjs --full',
    );
    expect(Object.values(packageJson.scripts).filter((script) => /\bkerf-ui-doctor\b/.test(script))).toEqual([]);
  });

  it('HS2-N9X6D5 keeps browser fixture timers for measured windows and cadence only', () => {
    const read = (name: string) => readFileSync(new URL(`../scripts/${name}`, import.meta.url), 'utf8');
    const stable = read('stable-dev.e2e.test.mjs');
    const scale = read('scale-stress.mjs');
    const profile = read('change-stream-worker-profile.mjs');
    expect(stable.match(/\.waitForTimeout\(/g)).toHaveLength(2);
    expect(stable).toContain('waitForTimeout(reconnectObservationMs)');
    expect(stable).toContain('waitForTimeout(lateReloadObservationMs)');
    expect(stable).toContain("response.url().includes('/migration-jobs')");
    // A 202 or a generic app control is not migration readiness: both pages wait for the rendered job banner.
    expect(stable.match(/await renderedImportJob\((?:wide|narrow)\)/g)).toHaveLength(2);
    expect(stable).toContain('[data-component="hs1-job-banner"]');
    expect(scale.match(/\.waitForTimeout\(/g)).toHaveLength(1);
    expect(scale).toContain('waitForTimeout(redundantRequestObservationMs)');
    expect(profile.match(/\.waitForTimeout\(/g)).toHaveLength(1);
    expect(profile).toContain('waitForTimeout(clickCadenceMs)');
    expect(profile).toContain('lastVisibleChurnSlug');
  });

  it('HS2-XT3BA1 opens keyboard context menus only through the shared Shift+F10 helper', () => {
    // A surface that checks the context-menu key or Shift+F10 itself skips the shared Chromium echo guard and
    // text-field rule (HS2-PR3HXJ), so it may open twice or take an editor's or terminal's own key. Wire
    // `wireKeyboardContextMenu`, or call `isContextMenuKey`, from `src/keyboard-context-menu.ts` instead.
    const src = import.meta.dirname;
    // The helper owns the one key definition. Add an entry only with the ticket that needs it.
    const allowed = new Set(['keyboard-context-menu.ts']);
    const offenders: string[] = [];
    const visit = (directory: string) => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) visit(path);
        else if (/\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name)) {
          const name = relative(src, path).split(sep).join('/');
          if (allowed.has(name)) continue;
          readFileSync(path, 'utf8')
            .split('\n')
            .forEach((line, index) => {
              if (/['"`](?:ContextMenu|F10|Shift\+F10)['"`]/.test(line)) offenders.push(`${name}:${index + 1}`);
            });
        }
      }
    };
    visit(src);
    expect(offenders).toEqual([]);
    // The helper still defines both keys, so the allowlist entry stays meaningful.
    const helper = readFileSync(join(src, 'keyboard-context-menu.ts'), 'utf8');
    expect(helper).toMatch(/event\.key === 'ContextMenu'/);
    expect(helper).toMatch(/event\.key === 'F10'/);
  });

  it('HS2-AW6B2D converts module URLs to paths only through fileURLToPath or import.meta.dirname', () => {
    // On Windows a file URL's `.pathname` is `/D:/a/...`, which `resolve()` turns into `D:\D:\a\...`, and
    // `import()` refuses a bare `C:\...` path. Use `import.meta.dirname`, `fileURLToPath(url)` or
    // `pathToFileURL(path).href` instead.
    const webRoot = join(import.meta.dirname, '..');
    const offenders: string[] = [];
    const visit = (directory: string) => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) visit(path);
        else if (/\.(?:[cm]?[jt]s|tsx)$/.test(entry.name))
          readFileSync(path, 'utf8')
            .split('\n')
            .forEach((line, index) => {
              if (/import\.meta\.url\)\.pathname/.test(line))
                offenders.push(`${relative(webRoot, path).split(sep).join('/')}:${index + 1}`);
            });
      }
    };
    for (const directory of ['src', 'tests', 'scripts']) visit(join(webRoot, directory));
    expect(offenders).toEqual([]);
  });

  describe('HS2-RY22P6 shares configuration setup across actual Node lint proofs', { timeout: 30_000 }, () => {
    const webRoot = join(import.meta.dirname, '..');
    const eslint = new ESLint({ cwd: webRoot });
    const scripts = readdirSync(join(webRoot, 'scripts'))
      .filter((name) => /\.(?:mjs|mts)$/.test(name))
      .map((name) => `scripts/${name}`);
    beforeAll(async () => {
      // Config/plugin loading is shared setup, not the first file's lint work (HS2-RY22P6).
      await eslint.calculateConfigForFile(join(webRoot, 'eslint.config.mjs'));
    }, 30_000);
    // HS2-2SPPTQ: preserve every real lint input without aggregating their work into one timed case.
    it.each([...scripts, 'eslint.config.mjs'])('HS2-2SPPTQ preserves HS2-HK6KMT lint coverage for %s', async (name) => {
      const filePath = join(webRoot, name);
      expect(await eslint.isPathIgnored(filePath)).toBe(false);
      const realResults = await eslint.lintFiles([filePath]);
      expect(realResults.map((result) => result.filePath)).toEqual([filePath]);
      expect(realResults.every((result) => result.errorCount === 0 && result.warningCount === 0)).toBe(true);
    });

    it('HS2-2SPPTQ preserves HS2-HK6KMT rejection through the actual Node lint route', async () => {
      const [invalid] = await eslint.lintText('const value = missingReference;\n', {
        filePath: join(webRoot, 'scripts/hs2-hk6kmt-invalid.mjs'),
      });
      expect(invalid?.messages.map((message) => message.ruleId)).toContain('no-undef');
    });

    describe('typed src lint proofs', () => {
      beforeAll(async () => {
        // HS2-3MM6RZ: the cold TS program took 61 s at peak Mac load. Only typed proofs wait for it.
        // Keep the shared warm-up from HS2-3VCGG1. Each proof still runs its own lint.
        await eslint.lintText('export {};\n', { filePath: join(webRoot, 'src/trailing-task.test.ts') });
      }, 90_000);

      it('HS2-2J1VE6 rejects the inline caught-value text idiom outside errorText()', async () => {
        const idiom =
          'export const text = (reason: unknown) => (reason instanceof Error ? reason.message : String(reason));\n';
        const [elsewhere] = await eslint.lintText(idiom, { filePath: join(webRoot, 'src/server-busy.ts') });
        expect(elsewhere?.messages.map((message) => message.ruleId)).toContain('no-restricted-syntax');
        const [helper] = await eslint.lintText(idiom, { filePath: join(webRoot, 'src/json-value.ts') });
        expect(helper?.messages.map((message) => message.ruleId)).not.toContain('no-restricted-syntax');
        expect(readFileSync(join(webRoot, 'src/json-value.ts'), 'utf8')).toContain('export function errorText(');
      });

      it('HS2-K5E2KF rejects imports of the trailing-task implementation', async () => {
        const [invalid] = await eslint.lintText(
          "import { createTrailingTaskInternal } from './trailing-task-internal';\n",
          {
            filePath: join(webRoot, 'src/trailing-task.test.ts'),
          },
        );
        expect(invalid?.messages.map((message) => message.ruleId)).toContain('no-restricted-imports');
        const publicSource = readFileSync(join(webRoot, 'src/trailing-task.ts'), 'utf8');
        expect(publicSource.match(/^export (?:interface|function).*$/gm)).toEqual([
          'export interface TrailingTask<T> {',
          'export function createTrailingTask<T>(delayMs: number, run: (value: T) => void): TrailingTask<T> {',
        ]);
      });

      it('HS2-ECT6FE rejects every form of the web APIs the desktop webview cannot show (HS2-JVSFES, HS2-WMZ6Z5)', async () => {
        const forms = [
          "alert('a');",
          "confirm('a');",
          "prompt('a');",
          "window.alert('a');",
          "window.confirm('a');",
          "window.prompt('a');",
          "globalThis.confirm('a');",
          "self.prompt('a');",
          "open('https://example.test');",
          "window.open('https://example.test');",
          "globalThis.open('https://example.test');",
        ];
        const [result] = await eslint.lintText(`${forms.join('\n')}\n`, {
          filePath: join(webRoot, 'src/child-process.ts'),
        });
        const banned = new Set(['no-alert', 'no-restricted-globals', 'no-restricted-properties']);
        const flaggedLines = new Set(
          defined(result)
            .messages.filter((message) => banned.has(message.ruleId ?? ''))
            .map((message) => message.line),
        );
        expect([...flaggedLines].sort((left, right) => left - right)).toEqual(forms.map((_, index) => index + 1));
      });
    });

    it('HS2-ECT6FE HS2-6S1346 HS2-0A7FWS allows no native dialog and opens windows only through openExternal', () => {
      let dialogs = 0;
      const windowOpeners: string[] = [];
      const scan = (directory: string) => {
        for (const entry of readdirSync(directory, { withFileTypes: true })) {
          const path = join(directory, entry.name);
          if (entry.isDirectory()) scan(path);
          else if (/\.tsx?$/.test(entry.name) && !entry.name.endsWith('.test.ts')) {
            const source = readFileSync(path, 'utf8');
            // Any suppressed alert, confirm, or prompt counts, whatever ticket its reason names.
            dialogs += source.match(/eslint-disable[^\n]*\bno-alert\b/g)?.length ?? 0;
            // Any suppressed window.open (the only no-restricted-properties use for it).
            for (const match of source.match(/eslint-disable[^\n]*\bno-restricted-properties\b[^\n]*/g) ?? [])
              if (/open|window|HS2-0A7FWS/i.test(match))
                windowOpeners.push(relative(webRoot, path).split(sep).join('/'));
          }
        }
      };
      scan(join(webRoot, 'src'));
      // Confirmations use the shared in-app ConfirmationDialog (HS2-6S1346). New windows go through
      // src/open-external.ts, which the desktop shell routes to the system browser (HS2-0A7FWS).
      expect(dialogs).toBe(0);
      expect(windowOpeners).toEqual(['src/open-external.ts']);
    });
  });

  it('HS2-6ABCVC keeps the four Kerf packages on one exact version', () => {
    const versions = [
      packageJson.dependencies.kerfjs,
      packageJson.dependencies['@kerfjs/ui'],
      packageJson.devDependencies['create-kerf-component'],
      packageJson.devDependencies['eslint-plugin-kerfjs'],
    ];
    expect(new Set(versions).size).toBe(1);
    for (const version of versions) {
      expect(version).toMatch(/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/);
    }
  });

  it('HS2-WMZ6Z5 runs all replacement-parent flows in the required WebKit route', () => {
    const packageSource = readFileSync(new URL('../package.json', import.meta.url), 'utf8');
    const script = packageSource.match(/"test:ci:webkit": "([^"]+)"/)?.[1];
    expect(script).toContain('tests/providers.spec.ts');
    expect(script).toContain('tests/native-prompt-replacements.spec.ts');
    expect(script).toContain('--browser=webkit');
    expect(script).toContain('--grep @ci-webkit');
    const flows = readFileSync(new URL('../tests/native-prompt-replacements.spec.ts', import.meta.url), 'utf8');
    expect(flows.match(/@ci-smoke @ci-webkit/g)).toHaveLength(3);
  });

  it('HS2-FMKC4Q runs the Edit Command resize regression in the required WebKit route', () => {
    // Only engines without moveBefore (WebKit) closed the popover when the morph moved its ancestor.
    const packageSource = readFileSync(new URL('../package.json', import.meta.url), 'utf8');
    const script = packageSource.match(/"test:ci:webkit": "([^"]+)"/)?.[1];
    expect(script).toContain('tests/providers.spec.ts');
    const spec = readFileSync(new URL('../tests/providers.spec.ts', import.meta.url), 'utf8');
    expect(spec.match(/wide-narrow-wide resize \(HS2-FMKC4Q\) @ci-webkit'/g)).toHaveLength(1);
  });

  it('HS2-9HPSW9 runs the note click re-flow regression in the required WebKit route', () => {
    // WebKit has no scroll anchoring, so it is the stricter engine for the HS2-628K80 re-flow.
    const packageSource = readFileSync(new URL('../package.json', import.meta.url), 'utf8');
    const script = packageSource.match(/"test:ci:webkit": "([^"]+)"/)?.[1];
    expect(script).toContain('tests/note-click-reflow.spec.ts');
    const spec = readFileSync(new URL('../tests/note-click-reflow.spec.ts', import.meta.url), 'utf8');
    expect(spec.match(/\(\$\{surface\}\) @ci-webkit`/g)).toHaveLength(1);
  });

  it('HS2-5XKC4C runs the phone bottom-edge drawer regression in the required WebKit route', () => {
    // Chromium sampled the frame before Workbench published its restore-corner clearance and passed
    // early; only WebKit observed the settled padding, so the check must run there to stay honest.
    const packageSource = readFileSync(new URL('../package.json', import.meta.url), 'utf8');
    const script = packageSource.match(/"test:ci:webkit": "([^"]+)"/)?.[1];
    expect(script).toContain('tests/shell-composition.spec.ts');
    const spec = readFileSync(new URL('../tests/shell-composition.spec.ts', import.meta.url), 'utf8');
    expect(spec.match(/through the drawer state \(HS2-DR549A\) @ci-webkit'/g)).toHaveLength(1);
    expect(spec).not.toContain('.toBe(ordinary + 34)');
  });

  it('HS2-SSD28G runs the per-run CI chips regression in the required WebKit route', () => {
    // The maintainer uses Safari; CI otherwise ran the shipped sidebar's per-run chips only in Chromium.
    const packageSource = readFileSync(new URL('../package.json', import.meta.url), 'utf8');
    const script = packageSource.match(/"test:ci:webkit": "([^"]+)"/)?.[1];
    expect(script).toContain('tests/project-live-section.spec.ts');
    const spec = readFileSync(new URL('../tests/project-live-section.spec.ts', import.meta.url), 'utf8');
    // HS2-NJE8DW renamed it: the passive Live line has chips but no expanded rows.
    expect(spec.match(/its own chip @ci-webkit'/g)).toHaveLength(1);
    // HS2-JR5ADM: the CI clock's fixed-row regression also runs in the WebKit route.
    expect(spec.match(/when the CI clock changes format @ci-webkit'/g)).toHaveLength(1);
    // HS2-CZ0NY7: the Live line's "…" menu keyboard route (Tab, open, Clear CI Status, focus) runs in WebKit too.
    expect(spec.match(/from the Live line "…" menu by keyboard @ci-webkit'/g)).toHaveLength(1);
    // HS2-FVM9S7: that same WebKit test proves the Queue's empty-state copy beside a running job row is whole.
    expect(spec.match(/HS2-FVM9S7: the Queue's empty-state copy/g)).toHaveLength(1);
    expect(spec.match(/@ci-webkit/g)).toHaveLength(3);
  });

  it('HS2-KXDYT0 runs the cross-column ticket drag regressions in the required WebKit route', () => {
    // WebKit takes a crossing move's drop operation from `dragenter` (HS2-SSD28G); Chromium repeats
    // `dragover` on every move, so only WebKit catches a column that accepts on `dragover` alone.
    const packageSource = readFileSync(new URL('../package.json', import.meta.url), 'utf8');
    const script = packageSource.match(/"test:ci:webkit": "([^"]+)"/)?.[1];
    expect(script).toContain('tests/ticket-groups.spec.ts');
    const spec = readFileSync(new URL('../tests/ticket-groups.spec.ts', import.meta.url), 'utf8');
    expect(spec.match(/'HS2-PRXD39 drags tickets into and out of groups @ci-webkit'/g)).toHaveLength(1);
    expect(
      spec.match(/'HS2-1BBXER keeps a column’s drop highlight while the pointer crosses its children @ci-webkit'/g),
    ).toHaveLength(1);
    // HS2-M8K44J: the phone list keeps its offset when a group menu closes, which only WebKit lost.
    expect(
      spec.match(/'HS2-0267SC keeps the phone list still when a render lands as the group menu opens @ci-webkit'/g),
    ).toHaveLength(1);
    // HS2-S6DZTY: focus after a settings-row delete or merge is engine-sensitive (WebKit never
    // focuses a clicked row), so the restore runs in the WebKit route too.
    expect(
      spec.match(/'HS2-S6DZTY moves focus to the nearest remaining group row after a delete or merge @ci-webkit'/g),
    ).toHaveLength(1);
    expect(spec.match(/'HS2-XAVQH2 shows a focused settings list row’s whole focus ring @ci-webkit'/g)).toHaveLength(1);
    // HS2-55RC78: a group drop sent while the column drop's status reply is held; the flake it fixes
    // surfaced in WebKit, so the regression runs in the WebKit route too.
    expect(
      spec.match(/'HS2-55RC78 a group drop while the status drop is still answering keeps both changes @ci-webkit'/g),
    ).toHaveLength(1);
    expect(spec.match(/@ci-webkit/g)).toHaveLength(6);
  });

  it('HS2-21YB1W runs the in-page attachment-group and command-list drags in the required WebKit route', () => {
    // HS2-1CW64N made these targets accept on `dragenter`; only WebKit drops right after an enter-only move.
    const packageSource = readFileSync(new URL('../package.json', import.meta.url), 'utf8');
    const script = packageSource.match(/"test:ci:webkit": "([^"]+)"/)?.[1];
    expect(script).toContain('tests/in-page-drags.spec.ts');
    const spec = readFileSync(new URL('../tests/in-page-drags.spec.ts', import.meta.url), 'utf8');
    expect(
      spec.match(
        /'HS2-21YB1W moves an attachment to another group when released right after crossing onto it @ci-webkit'/g,
      ),
    ).toHaveLength(1);
    expect(
      spec.match(/'HS2-21YB1W reorders a command when released right after crossing onto another row @ci-webkit'/g),
    ).toHaveLength(1);
    expect(spec.match(/@ci-webkit/g)).toHaveLength(2);
  });

  it('HS2-3KQVNM runs the drawer chat end-following resize regression in the required WebKit route', () => {
    // WebKit has no scroll anchoring, so a late drawer reflow after a narrow-to-wide resize left a stale
    // position that once unpinned a transcript following its end; only WebKit catches that.
    const packageSource = readFileSync(new URL('../package.json', import.meta.url), 'utf8');
    const script = packageSource.match(/"test:ci:webkit": "([^"]+)"/)?.[1];
    expect(script).toContain('tests/providers.spec.ts');
    const spec = readFileSync(new URL('../tests/providers.spec.ts', import.meta.url), 'utf8');
    expect(
      spec.match(/drawer chat's last message clear of its composer after a turn \(HS2-4J9QFX\) @ci-webkit"/g),
    ).toHaveLength(1);
    // HS2-AP142N: the sheet's Kerf companion sizing and gap press run in the required WebKit route too.
    expect(spec.match(/sheet's Kerf companion at \$\{viewport\.width\}px @ci-webkit`/g)).toHaveLength(1);
    // HS2-3QWC22: App Settings › General's Add Disk… toolbar pill across widths runs in WebKit too.
    expect(
      spec.match(/'HS2-3QWC22 Add Disk… is the General page toolbar pill, not an in-page button @ci-webkit'/g),
    ).toHaveLength(1);
    expect(spec.match(/@ci-webkit/g)).toHaveLength(9);
  });

  it('HS2-6MSJ4Q runs the terminal tab status-icon alignment regression in the required WebKit route', () => {
    // WebKit has no scroll anchoring, so a growing demo above the tab states moved them between box
    // reads; the WebKit route keeps the settled, one-frame alignment check honest.
    const packageSource = readFileSync(new URL('../package.json', import.meta.url), 'utf8');
    const script = packageSource.match(/"test:ci:webkit": "([^"]+)"/)?.[1];
    expect(script).toContain('tests/terminal-drawer.spec.ts');
    const spec = readFileSync(new URL('../tests/terminal-drawer.spec.ts', import.meta.url), 'utf8');
    expect(spec.match(/on terminal tabs at \$\{width\}px \(HS2-EV1XK3\) @ci-webkit`/g)).toHaveLength(1);
    expect(spec.match(/@ci-webkit/g)).toHaveLength(1);
  });

  it('HS2-WM3SBV ignores generated web target files globally', () => {
    const config = readFileSync(new URL('../eslint.config.mjs', import.meta.url), 'utf8');
    const globalIgnores = config.match(/ignores: \[([\s\S]*?)\]/)?.[1];
    expect(globalIgnores).toContain("'target/**'");
    expect(globalIgnores?.match(/'target\/\*\*'/g)).toHaveLength(1);
  });

  it('HS2-ZGVG8T renders disclosures with Kerf Disclosure, never a hand-built native details element', () => {
    // Kerf's component selection: "Do not hand-build a details element with its own marker CSS"; use
    // Disclosure (@kerfjs/ui/disclosure). Tests, which may assert on Kerf's rendered <details>, are exempt.
    const offenders: string[] = [];
    const scan = (directory: string) => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) scan(path);
        else if (/\.[jt]sx?$/.test(entry.name) && !/\.(?:dom\.)?test\.[jt]sx?$/.test(entry.name)) {
          const source = readFileSync(path, 'utf8').replace(/^\s*(?:\/\/|\*).*$/gm, '');
          if (/<details[\s>]|<summary[\s>]|createElement\(\s*['"](?:details|summary)['"]/.test(source))
            offenders.push(
              relative(import.meta.dirname, path)
                .split(sep)
                .join('/'),
            );
        } else if (entry.name.endsWith('.css')) {
          const css = readFileSync(path, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
          if (/(?:^|[\s,>+~(])(?:details|summary)(?=[\s,.:[>{)]|$)/m.test(css))
            offenders.push(
              relative(import.meta.dirname, path)
                .split(sep)
                .join('/'),
            );
        }
      }
    };
    scan(import.meta.dirname);
    expect(offenders).toEqual([]);
  });

  it('hs2_tb9yar_milestone_signal_cards renders inspector signal tickets with the shared TicketRow', () => {
    // Reviewer correction (HS2-TB9YAR): milestone signal sections reuse the production ticket card,
    // never a milestone-only ticket visualization. The only other rendering is the identity fallback
    // shown before the member rows load (a ListItem wired to the open action).
    const source = readFileSync(new URL('components/milestone-inspector.tsx', import.meta.url), 'utf8').replace(
      /^\s*(?:\/\/|\*).*$/gm,
      '',
    );
    const card = /function signalCard\([\s\S]*?\n}\n/.exec(source)?.[0] ?? '';
    expect(card, 'signalCard').not.toBe('');
    expect(card).toMatch(/<TicketRow\b/);
    expect(card).toMatch(/presentation="column"/);
    expect(card.match(/<[A-Z][A-Za-z]*\b/g)?.sort()).toEqual(['<ListItem', '<TicketRow']);
    expect(source).toMatch(/import \{ TicketRow, type TicketRowProps \} from '\.\/ticket-row';/);
    expect(source).not.toMatch(/class="milestone-[^"]*(?:card|ticket)/);
  });
  it('hs2_msqqvp_milestone_signal_columns reuse the shared board column without a sunken panel', () => {
    // Reviewer correction (HS2-MSQQVP): the inspector's signal categories are the grid ticket
    // sidebar's column board (TicketBoard + TicketBoardColumn), never a copied column, and they sit on
    // the inspector's own surface (HS2-K92FGN), not a SunkenPanel.
    const source = readFileSync(new URL('components/milestone-inspector.tsx', import.meta.url), 'utf8').replace(
      /^\s*(?:\/\/|\*).*$/gm,
      '',
    );
    expect(source).toMatch(/import \{ TicketBoard \} from '\.\/ticket-board';/);
    expect(source).toMatch(/<TicketBoard\b/);
    expect(source).toMatch(/header: 'heading'/);
    expect(source).not.toMatch(/SunkenPanel|sunken-panel/);
    expect(source).not.toMatch(/ColumnTrack|class="[^"]*column/);
  });
  it('hs2_c8p3dq_ticket_card_context_line has one neutral name everywhere', () => {
    // Reviewer correction (HS2-C8P3DQ): the ticket card's context line serves the Orchestration view,
    // the Workers view and the milestone inspector, so it is named for itself, not for Orchestration.
    const retired =
      /\bTicketRowOrchestration\b|\bOrchestrationLine\b|ticket-list-row__orchestration|data-row-orchestration|data-orchestration-part/;
    const offenders: string[] = [];
    const walk = (directory: string) => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) walk(path);
        else if (
          /\.(?:tsx?|css)$/.test(entry.name) &&
          entry.name !== 'eslint-policy.test.ts' &&
          retired.test(readFileSync(path, 'utf8'))
        )
          offenders.push(
            relative(join(import.meta.dirname, '..'), path)
              .split(sep)
              .join('/'),
          );
      }
    };
    walk(import.meta.dirname);
    walk(join(import.meta.dirname, '../tests'));
    expect(offenders).toEqual([]);
    const row = readFileSync(join(import.meta.dirname, 'components/ticket-row.tsx'), 'utf8');
    expect(row).toMatch(/\n {2}contextLine\?: TicketRowContextLine;/);
    expect(row).not.toMatch(/\n {2}orchestration\?:/);
  });
  it('HS2-GXJTSE insets every shell banner like ShellBanner: 8px around and between', () => {
    // The shell's banner slot (hot-sheet-shell.tsx `banner={…}`) stacks banners 8px from its sides,
    // top, and bottom and 8px apart: each banner takes only the Kerf List's top control inset, and the
    // slot's bottom padding ends the stack. Side insets on some banners and top+bottom insets on
    // another left the stack with two side insets and a doubled gap (HS2-GXJTSE).
    const shell = readFileSync(join(import.meta.dirname, 'features/hot-sheet-shell.tsx'), 'utf8'),
      slot = /\n\s+banner=\{([\s\S]*?)\n\s+pageHeader=/.exec(shell)?.[1] ?? '',
      names = [
        ...new Set(
          [...slot.matchAll(/<([A-Z]\w*Banner\w*)\b|\{([A-Z]\w*Banner)\(/g)].map((m) => m.slice(1).find(Boolean) ?? ''),
        ),
      ];
    expect(names.length).toBeGreaterThan(10);
    const components = join(import.meta.dirname, 'components'),
      sources = readdirSync(components)
        .filter((name) => name.endsWith('.tsx'))
        .map((name) => readFileSync(join(components, name), 'utf8')),
      offenders: string[] = [];
    for (const name of names) {
      const source = sources.find((text) => new RegExp(`export function ${name}\\b`).test(text));
      if (!source) {
        offenders.push(`${name}: not found`);
        continue;
      }
      const body = source.slice(source.search(new RegExp(`export function ${name}\\b`)));
      const end = body.indexOf('\nexport function ', 1);
      const own = end > 0 ? body.slice(0, end) : body;
      // Composes ShellBanner, delegates to another banner component, or insets only the top.
      const insets = [...own.matchAll(/controlInsets="(\w+)"/g)].map((m) => m[1]);
      const ok =
        /<ShellBanner\b/.test(own) ||
        (insets.length > 0 && insets.every((value) => value === 't')) ||
        (!/<StateBanner\b/.test(own) && /<[A-Z]\w*Banner\b/.test(own));
      if (!ok) offenders.push(name);
    }
    expect(offenders).toEqual([]);
  });

  it('HS2-GFZYCZ never runs an infinite animation on a shape inside an SVG', () => {
    // WebKit composites a transform animation on a CSS box (an outer <svg>, a span) but repaints an
    // animated SVG shape every frame. An infinite one kept an idle Safari web app at 20% CPU or more per
    // indicator for as long as it showed (HS2-GFZYCZ). Animate the <svg> box itself instead.
    const shapes = new Set(['path', 'circle', 'rect', 'line', 'polyline', 'polygon', 'ellipse', 'g', 'use', 'text']);
    const files = (directory: string, extension: string): string[] =>
      readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) return files(path, extension);
        return entry.name.endsWith(extension) && !entry.name.includes('.test.') ? [path] : [];
      });
    const markup = files(import.meta.dirname, '.tsx')
      .map((path) => readFileSync(path, 'utf8'))
      .join('\n');
    const offenders: string[] = [];
    let infinite = 0;
    for (const path of files(import.meta.dirname, '.css')) {
      const css = readFileSync(path, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
      for (const [, selectors, body] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
        if (!/animation(?:-iteration-count)?\s*:[^;]*\binfinite\b/.test(defined(body))) continue;
        infinite += 1;
        for (const selector of defined(selectors).split(',')) {
          const subject =
            selector
              .trim()
              .split(/[\s>+~]+/)
              .pop() ?? '';
          const tag = /^[a-z][\w-]*/.exec(subject)?.[0];
          const classes = [...subject.matchAll(/\.([\w-]+)/g)].map((match) => match[1]);
          const tags = classes.flatMap((name) =>
            [...markup.matchAll(new RegExp(`<([a-z][\\w-]*)\\b[^>]*\\bclass="[^"]*\\b${name}\\b`, 'g'))].map(
              (match) => match[1],
            ),
          );
          for (const candidate of [tag, ...tags])
            if (candidate && shapes.has(candidate))
              offenders.push(`${relative(import.meta.dirname, path)}: ${selector.trim()} animates <${candidate}>`);
        }
      }
    }
    // The project tab's activity ring and the server-busy bars are the app's infinite animations today.
    expect(infinite).toBeGreaterThanOrEqual(2);
    expect(offenders).toEqual([]);
  });

  it('HS2-N2HB7G reads the machine homes only through the shared blank-as-unset helper', () => {
    // `??` resolved `HOTSHEET_HOME=""` against the working directory and `||` kept whitespace-only
    // values; `machine-home.ts` applies the Rust `machine_home` rule (HS2-1D4DQF) for every bridge.
    const read = /\.\s*HOTSHEET_(?:LEGACY_)?HOME\b|\[\s*['"`]HOTSHEET_(?:LEGACY_)?HOME['"`]\s*\]/;
    const offenders: string[] = [];
    const check = (path: string) => {
      const source = readFileSync(path, 'utf8').replace(/^\s*(?:\/\/|\*).*$/gm, '');
      if (read.test(source))
        offenders.push(
          relative(join(import.meta.dirname, '..'), path)
            .split(sep)
            .join('/'),
        );
    };
    const scan = (directory: string) => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) scan(path);
        else if (/\.[cm]?[jt]sx?$/.test(entry.name) && !/\.test\.[jt]sx?$/.test(entry.name)) check(path);
      }
    };
    scan(import.meta.dirname);
    for (const name of ['vite.config.ts', 'vitest.config.ts', 'playwright.config.ts'])
      check(join(import.meta.dirname, '..', name));
    expect(offenders).toEqual(['src/machine-home.ts']);
  });

  it('HS2-GVSJ5Y reads every other path-valued HOTSHEET_* variable through nonBlank', () => {
    // `||`, `??`, and truthiness kept whitespace-only overrides as paths, and `??` resolved an empty
    // HOTSHEET_REPO_ROOT against the working directory. Every read from an environment record, by
    // name or through `[variable]`, must be the direct argument of `nonBlank` (HS2-N2HB7G's rule).
    const names = [
      'HOTSHEET_REPO_ROOT',
      'HOTSHEET_CLI_BIN',
      'HOTSHEET_MIGRATE_BIN',
      'HOTSHEET_SERVER_BIN',
      'HOTSHEET_HOOK_CLI_BIN',
      'HOTSHEET_MCP_BIN',
      'HOTSHEET_MIGRATOR',
      'HOTSHEET_MIGRATION_JOBS',
      'HOTSHEET_CLIENT_READY_FILE',
      'HOTSHEET_DEV_LATENCY_LOG',
      'HOTSHEET_VITE_CACHE_DIR',
      // HS2-H3X4JB: the stable-dev shared dependency pre-bundle store.
      'HOTSHEET_VITE_SHARED_DEPS_DIR',
      'HOTSHEET_DESKTOP_STORAGE_DIRECTORY',
      // HS2-MVF6X3: the plain-Node launchers in scripts/ use the non-blank.mjs twin.
      'HOTSHEET_WEB_STABLE_TEMP_ROOT',
      'HOTSHEET_WEB_STABLE_SOURCE_ROOT',
      'HOTSHEET_WEB_STABLE_DEPS_CACHE',
      'HOTSHEET_DESKTOP_NODE',
    ].join('|');
    const read = new RegExp(
      String.raw`\b(?:process\.env|environment|env)(?:\.\s*(?:${names})\b|\[\s*['"\x60](?:${names})['"\x60]\s*\]|\[\s*variable\s*\])`,
      'g',
    );
    const offenders: string[] = [];
    const check = (path: string) => {
      const source = readFileSync(path, 'utf8').replace(/^\s*(?:\/\/|\*).*$/gm, '');
      const file = relative(join(import.meta.dirname, '..'), path)
        .split(sep)
        .join('/');
      for (const match of source.matchAll(read)) {
        const before = source.slice(0, match.index),
          after = source.slice(match.index + match[0].length);
        if (/^\s*=(?!=)/.test(after)) continue;
        if (!/\bnonBlank\(\s*$/.test(before)) offenders.push(`${file}: ${match[0]}`);
      }
    };
    const scan = (directory: string) => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) scan(path);
        else if (/\.[cm]?[jt]sx?$/.test(entry.name) && !/\.test\.[jt]sx?$/.test(entry.name)) check(path);
      }
    };
    scan(import.meta.dirname);
    for (const name of ['vite.config.ts', 'vitest.config.ts', 'playwright.config.ts'])
      check(join(import.meta.dirname, '..', name));
    // HS2-MVF6X3: the scripts/ launchers too; their test files set these variables rather than read them.
    const scripts = join(import.meta.dirname, '..', 'scripts');
    for (const entry of readdirSync(scripts))
      if (/\.mjs$/.test(entry) && !/\.test\.mjs$/.test(entry)) check(join(scripts, entry));
    expect(offenders).toEqual([]);
  });

  it('HS2-7M74VQ lets the kernel pick each test-spawned production host port', () => {
    // A port probed free and released before a slow build can be taken by a concurrent test, so a
    // test passes `--port 0` and reads the origin the host announces (HS2-VZDF1S pattern).
    const scripts = join(import.meta.dirname, '..', 'scripts');
    const offenders = readdirSync(scripts)
      .filter((entry) => /\.test\.mjs$/.test(entry))
      .filter((entry) =>
        /local-host\.js'\),\s*'--port',\s*(?!\s|'0')/.test(readFileSync(join(scripts, entry), 'utf8')),
      );
    expect(offenders).toEqual([]);
  });

  it('HS2-FTHRV5 keeps test captures out of the shared temp root', () => {
    // Fixed-name screenshots written straight into tmpdir() piled up there and overwrote each other
    // across concurrent runs. A capture goes to an opt-in directory or the test's own mkdtemp
    // workspace, which its teardown removes.
    const loose = [
      /(?:\?\?|\|\|)\s*(?:os\.)?tmpdir\(\)/,
      /\bjoin\(\s*(?:os\.)?tmpdir\(\)\s*,\s*['"\x60][^'"\x60]*\.(?:png|jpe?g|webp|webm|zip)['"\x60]/,
    ];
    const root = join(import.meta.dirname, '..');
    const offenders: string[] = [];
    const scan = (directory: string) => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) scan(path);
        else if (/\.(?:test|spec)\.[cm]?[jt]s$/.test(entry.name)) {
          const source = readFileSync(path, 'utf8').replace(/^\s*(?:\/\/|\*).*$/gm, '');
          if (loose.some((pattern) => pattern.test(source))) offenders.push(relative(root, path).split(sep).join('/'));
        }
      }
    };
    for (const directory of ['src', 'tests', 'scripts']) scan(join(root, directory));
    expect(offenders).toEqual([]);
  });

  it('HS2-1K6122 gives an action outcome through the toast, never an inline status line', () => {
    // The maintainer's rule (docs/ui-design-philosophy.md): a pressed action's success or failure is
    // announced through the app's toast. A component keeps a live region only for loading, a read
    // failure, or the persistent record of a failed change. This bug recurred several times, so each
    // inline message region is listed here with why it may stay; the list only shrinks.
    const allowed: Record<string, number> = {
      // Read failures, progress and persistent failure records; their action failures move to the
      // toast in HS2-M4P3QM.
      'command-settings-editor.tsx': 1,
      'guidance-settings.tsx': 1,
      'ticket-attachments.tsx': 1,
      'ticket-code-review.tsx': 2,
      // The server-busy message names the request in flight (state, not an outcome).
      'server-busy-message.tsx': 1,
    };
    const components = new URL('./components/', import.meta.url);
    const found: Record<string, number> = {};
    for (const name of readdirSync(components).filter((file) => file.endsWith('.tsx'))) {
      const source = readFileSync(new URL(name, components), 'utf8');
      // A status line that renders a success as its text: `>{status}` or `>{message || status}`.
      expect(source, name).not.toMatch(/>\s*\{\s*(?:[\w.]+\s*\|\|\s*)?(?:[\w.]+\.)?status\s*\}/);
      const regions = [...source.matchAll(/role="status"[^>]*>\s*\{\s*([\w.]*(?:message|Message)[\w.]*)\s*\}/g)];
      if (regions.length) found[name] = regions.length;
    }
    expect(found).toEqual(allowed);
  });

  it('HS2-8Z9VHH words every orchestration, session and remote refusal code the server can return', async () => {
    // Each error enum's `code()` in the server's orchestration model is an answer a person can see.
    const { ORCHESTRATION_REFUSALS } = await import('./orchestration-refusals');
    const model = new URL('../../../crates/hotsheet-ticketing/src/orchestration/', import.meta.url);
    const enums: Record<string, string> = {
      OrchestrationError: 'mod.rs',
      TargetOpError: 'mod.rs',
      DenialReason: 'actions.rs',
      AdmissionReason: 'capacity.rs',
      TargetFailure: 'contract.rs',
      SiteError: 'contract/sites.rs',
      GateError: 'gates.rs',
      PolicyDenial: 'policy.rs',
      ReadinessError: 'readiness.rs',
      RunError: 'runs.rs',
      SessionError: 'sessions.rs',
      ValidationError: 'validation.rs',
      // HS2-A4RVYA
      TemplateError: 'templates.rs',
      // HS2-KXKA7X
      TriggerError: 'triggers.rs',
    };
    const codes = new Set<string>();
    for (const [name, file] of Object.entries(enums)) {
      const source = readFileSync(new URL(file, model), 'utf8');
      const start = source.indexOf(`pub fn code(`, source.indexOf(`impl ${name} {`));
      const body = source.slice(start, source.indexOf('\n    }\n', start));
      const found = [...body.matchAll(/"([a-z0-9_]+)"/g)].map((match) => match[1]);
      expect(found.length, name).toBeGreaterThan(0);
      for (const code of found) codes.add(defined(code));
    }
    // The host's own setup failure (`TOOL_SETUP_FAILED`) is reported as a reason too.
    const cli = readFileSync(
      new URL('../../../crates/hotsheet-orchestration/src/orchestration/sessions.rs', import.meta.url),
      'utf8',
    );
    codes.add(defined(/TOOL_SETUP_FAILED: &str = "([a-z_]+)"/.exec(cli)![1]));
    expect([...codes].filter((code) => !(code in ORCHESTRATION_REFUSALS))).toEqual([]);
  });

  it('HS2-2Y535C words every reason the scheduler gives for a step it does not place', async () => {
    // `Blocker::code()` and the explain answer's own codes reach Why It Is Not Running as `reason`.
    const { schedulerReasonText } = await import('./orchestration-scheduler');
    const blocker = readFileSync(
      new URL('../../../crates/hotsheet-ticketing/src/orchestration/scheduler.rs', import.meta.url),
      'utf8',
    );
    const start = blocker.indexOf('pub fn code(', blocker.indexOf('impl Blocker {'));
    const codes = [...blocker.slice(start, blocker.indexOf('\n    }\n', start)).matchAll(/"([a-z0-9_]+)"/g)].map(
      (match) => match[1],
    );
    expect(codes.length).toBeGreaterThan(0);
    const explain = readFileSync(
      new URL('../../../crates/hotsheet-orchestration/src/orchestration/scheduler.rs', import.meta.url),
      'utf8',
    );
    const own = /answer\.reason = if view\.enabled \{\s*"([a-z_]+)"\s*\} else \{\s*"([a-z_]+)"/.exec(explain);
    expect(own).not.toBeNull();
    codes.push(own![1], own![2]);
    // An unworded code falls back to the code with spaces, which is what this case forbids.
    expect(codes.filter((code) => schedulerReasonText(defined(code)) === defined(code).replaceAll('_', ' '))).toEqual(
      [],
    );
  });

  it('HS2-GK6HC8 words every reason a role session is not started', async () => {
    // `RoleBlocker::code()` reaches the overview's Coordination Sessions, a card's Integration rows and the log.
    const { roleReasonPhrase } = await import('./orchestration-scheduler');
    const source = readFileSync(
      new URL('../../../crates/hotsheet-ticketing/src/orchestration/scheduler.rs', import.meta.url),
      'utf8',
    );
    const start = source.indexOf('pub fn code(', source.indexOf('impl RoleBlocker {'));
    const codes = [...source.slice(start, source.indexOf('\n    }\n', start)).matchAll(/"([a-z0-9_]+)"/g)].map(
      (match) => match[1],
    );
    expect(codes).toContain('dispatcher_not_started');
    const unworded = codes.filter((reason) => {
      const phrase = roleReasonPhrase({ standing: 'not_started', reason });
      return phrase === undefined || phrase === defined(reason).replaceAll('_', ' ');
    });
    expect(unworded).toEqual([]);
  });

  it('hs2_gm6a8w_permission_events_use_typed_builders in every spec (HS2-CSPDW8, HS2-Y59J3K, HS2-F3S1ZZ)', () => {
    // Permission and terminal nudges, ticket change and activity events, and the pending list mirror
    // the server's ChangeEvent and PermissionInfo shapes only through the shared typed builders; a
    // hand-written literal drifts (empty store, no project, a ticket slug for the tool, a `turn` the
    // nudge never carries, a placeholder ticket id or store, an activity event without its payload).
    const tests = new URL('../tests/', import.meta.url);
    const builders = readFileSync(new URL('server-event-fixtures.ts', tests), 'utf8');
    const nudgeLiteral = /[{,]\s*kind: '(?:permission_asked|permission_resolved|terminal_question|terminal_halted)'/;
    const builderLiterals = builders.split('\n').filter((line) => nudgeLiteral.test(line));
    expect(builderLiterals).toHaveLength(3);
    for (const line of builderLiterals)
      expect(line).toMatch(/^\s*(?:\)\s*=>\s*)?\(\{ store, kind: 'permission_\w+', id, slug/);
    expect(builders).toMatch(/const terminalEvent = \([^)]*\) =>\s*\(\{ store: '', kind, id, slug: ''/);
    expect(builders).toContain('): ServerPermissionInfo & Request => ({');
    expect(builders).toMatch(
      /const ticketChangeEvent = \([^)]*\) =>\s*\(\{ store: ticket\.connection_id, kind, id: ticket\.native_id, slug: ticket\.slug \}\)/,
    );
    expect(builders).toMatch(
      /const activityEvent = \(store: string, activity: ServerActivity\) =>\s*\(\{ store, kind: 'activity', id: activity\.id, slug: '', activity \}\)/,
    );
    expect(builders.match(/\bsatisfies ChangeEvent\b/g)).toHaveLength(6);
    const ticketChangeLiteral =
      /[{,]\s*kind: '(?:created|updated|deleted|changed|closed|moved|claimed|released|renewed|assigned|note_added|attachment_\w+)'/;
    const offenders: string[] = [];
    for (const name of readdirSync(tests).filter((entry) => entry.endsWith('.ts'))) {
      if (name === 'server-event-fixtures.ts') continue;
      const source = readFileSync(new URL(name, tests), 'utf8');
      source.split('\n').forEach((line, index) => {
        if (nudgeLiteral.test(line)) offenders.push(`${name}:${index + 1} hand-written nudge literal`);
        if (ticketChangeLiteral.test(line)) offenders.push(`${name}:${index + 1} hand-written ticket change literal`);
      });
      // A change event's `kind: 'activity'` is followed by its `id` and `slug`; a ticket note's
      // `kind: 'activity'` (followed by `created_at`) is not a change event.
      for (const match of source.matchAll(/[{,]\s*kind: 'activity'(?: as const)?,\s*id\b[^\n]*\n?\s*slug:/g))
        offenders.push(`${name}:${source.slice(0, match.index).split('\n').length} hand-written activity event`);
      // Builders replace both forms of a hand-written nudge: an `emit('<kind>')` shorthand, and a
      // spread that adds fields (such as a `turn` envelope) the server's nudge never carries.
      if (/emit\(\d*,?\s*'(?:terminal_|permission_)/.test(source)) offenders.push(`${name} emits a nudge by kind`);
      if (/\.\.\.(?:permission\w+Event|terminalEvent)\(/.test(source))
        offenders.push(`${name} extends a nudge builder`);
      if (/emit\(\d*,?\s*'activity'/.test(source)) offenders.push(`${name} emits an activity event by kind`);
      if (/const (?:permission\w+Event|pendingPermission|terminalEvent|ticketChangeEvent|activityEvent) =/.test(source))
        offenders.push(`${name} redefines a shared builder`);
    }
    expect(offenders).toEqual([]);
  });

  it('keeps the bootstrap and application runtime on the shared typed-rule baseline', () => {
    const config = readFileSync(new URL('../eslint.config.mjs', import.meta.url), 'utf8');
    expect(config).not.toContain("files: ['src/main.tsx']");
    expect(config).not.toContain("files: ['src/app/runtime.tsx']");
  });

  it('HS2-BMENC8 budgets only live production non-null assertions by file', () => {
    const root = join(import.meta.dirname, '..');
    const baseline: unknown = JSON.parse(readFileSync(join(root, 'eslint-suppressions.json'), 'utf8'));
    const observed: Record<string, { '@typescript-eslint/no-non-null-assertion': { count: number } }> = {};
    for (const entry of readdirSync(join(root, 'src'), { recursive: true, withFileTypes: true })) {
      if (!entry.isFile() || !/\.[cm]?tsx?$/u.test(entry.name) || /\.(?:test|spec|d)\.[cm]?tsx?$/u.test(entry.name))
        continue;
      const path = join(entry.parentPath, entry.name);
      const file = ts.createSourceFile(path, readFileSync(path, 'utf8'), {
        languageVersion: ts.ScriptTarget.Latest,
        jsDocParsingMode: ts.JSDocParsingMode.ParseNone,
      });
      let count = 0;
      const visit = (node: ts.Node) => {
        if (ts.isNonNullExpression(node)) count += 1;
        ts.forEachChild(node, visit);
      };
      visit(file);
      if (count > 0)
        observed[relative(root, path).split(sep).join('/')] = {
          '@typescript-eslint/no-non-null-assertion': { count },
        };
    }
    // ESLint rejects excess counts and unused entries on files it sees. This also catches deleted files.
    expect(observed).toEqual(baseline);
  });

  it('limits defensive-condition exceptions to explained next-line boundaries', () => {
    const source = readFileSync(new URL('./app/runtime.tsx', import.meta.url), 'utf8');
    const exceptions =
      source.match(
        /eslint-disable-next-line @typescript-eslint\/no-unnecessary-condition -- Defensive runtime boundary intentionally exceeds its total static type\./g,
      ) ?? [];
    // HS2-CPM8A5 removed the last one: keyed record reads go through entryOf(). The count only decreases.
    expect(exceptions).toEqual([]);
    expect(source).toContain("import { entryOf } from '../record-entry';");
    expect(source).not.toContain('eslint-disable @typescript-eslint/no-unnecessary-condition');
    expect(source).not.toContain('use-unknown-in-catch-callback-variable');
  });

  describe('HS2-X4CCDQ renders host readings only through HostResourceSummary and HostStatsPage', () => {
    /**
     * A second host readout (the retired HostGauges) missed review feedback applied to the others
     * (HS2-Y3E10H). Host hardware readings therefore render only through these two components; any
     * other component that takes host readings composes one of them and draws no host meter itself.
     * Demos and data modules may pass readings along; no source may bring HostGauges back.
     */
    const RENDERERS = new Set(['components/host-resource-summary.tsx', 'components/host-stats-page.tsx']);
    const HOST_READINGS = /\b(?:HostGaugeReadings|HostHardwareRow|HOST_HARDWARE_STATUS_LABELS)\b/;
    const COMPOSES_RENDERER = /<(?:HostResourceSummary|HostStatsPage)\b/;
    const DRAWS_HOST_METER =
      /<(?:CpuCoreMeter|HostResourceDial|Gauge|GlanceSparkline)\b|\bHOST_HARDWARE_STATUS_LABELS\b/;
    const withoutComments = (text: string) => text.replace(/\/\*[\s\S]*?\*\/|^\s*\/\/.*$/gm, '');

    function hostRendererViolations(name: string, text: string): string[] {
      const code = withoutComments(text);
      const violations: string[] = [];
      if (/\bHostGauges\b/.test(code)) violations.push(`${name}: HostGauges is retired`);
      const component = name.startsWith('components/') && name.endsWith('.tsx');
      if (RENDERERS.has(name) || !component || !HOST_READINGS.test(code)) return violations;
      if (!COMPOSES_RENDERER.test(code))
        violations.push(`${name}: takes host readings without rendering HostResourceSummary or HostStatsPage`);
      if (DRAWS_HOST_METER.test(code)) violations.push(`${name}: draws a host meter outside the two renderers`);
      return violations;
    }

    const srcRoot = import.meta.dirname;

    it('flags a third renderer and passes a composing parent', () => {
      const third = [
        "import type { HostGaugeReadings } from '../host-gauges';",
        'export function HostGauges({ readings }: { readings: HostGaugeReadings }) {',
        '  return <CpuCoreMeter cores={readings.cpuCores} />;',
        '}',
      ].join('\n');
      expect(hostRendererViolations('components/host-gauges.tsx', third)).toEqual([
        'components/host-gauges.tsx: HostGauges is retired',
        'components/host-gauges.tsx: takes host readings without rendering HostResourceSummary or HostStatsPage',
        'components/host-gauges.tsx: draws a host meter outside the two renderers',
      ]);
      const parent = [
        "import type { HostGaugeReadings } from '../host-gauges';",
        '// A comment naming HostGauges or <CpuCoreMeter> does not count.',
        'export function Parent({ host }: { host: HostGaugeReadings }) {',
        '  return <HostResourceSummary readings={host} />;',
        '}',
      ].join('\n');
      expect(hostRendererViolations('components/parent.tsx', parent)).toEqual([]);
      const renderer = third.replace('HostGauges(', 'HostStatsPage(');
      expect(hostRendererViolations('components/host-stats-page.tsx', renderer)).toEqual([]);
    });

    it('keeps every production source on the two renderers', () => {
      expect(existsSync(join(srcRoot, 'components/host-gauges.tsx'))).toBe(false);
      const violations: string[] = [];
      const visit = (directory: string) => {
        for (const entry of readdirSync(directory, { withFileTypes: true })) {
          const path = join(directory, entry.name);
          const name = relative(srcRoot, path).split(sep).join('/');
          if (entry.isDirectory()) visit(path);
          else if (/\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name))
            violations.push(...hostRendererViolations(name, readFileSync(path, 'utf8')));
        }
      };
      visit(srcRoot);
      expect(violations).toEqual([]);
    });
  });

  describe('HS2-RFBAQ2 exports one component per file', () => {
    /**
     * The exported components of one `.tsx` source: exported functions and exported `const`
     * function values whose names are PascalCase with at least one lowercase letter (so a
     * `COMMAND_ICONS` table is not a component).
     */
    function exportedComponents(path: string, text: string): string[] {
      const file = ts.createSourceFile(path, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
      const componentName = /^[A-Z](?=\w*[a-z])\w*$/;
      const exported = (node: ts.Node) =>
        ts.canHaveModifiers(node) &&
        (ts.getModifiers(node) ?? []).some((modifier) => modifier.kind === ts.SyntaxKind.ExportKeyword);
      const names: string[] = [];
      for (const statement of file.statements) {
        if (!exported(statement)) continue;
        if (ts.isFunctionDeclaration(statement) && statement.name && componentName.test(statement.name.text))
          names.push(statement.name.text);
        if (ts.isVariableStatement(statement))
          for (const declaration of statement.declarationList.declarations) {
            const initializer = declaration.initializer;
            if (
              ts.isIdentifier(declaration.name) &&
              componentName.test(declaration.name.text) &&
              initializer &&
              (ts.isArrowFunction(initializer) || ts.isFunctionExpression(initializer))
            )
              names.push(declaration.name.text);
          }
      }
      return names;
    }

    /**
     * Production files that may export more than one component, with the count each may not
     * exceed; the test fails when a file exceeds its count or an entry goes stale, so the list only
     * shrinks. HS2-MYCPKZ and HS2-FY0D9M split every HS2-RFBAQ2 entry, so it is empty: a new
     * multi-component file fails. `src/ux-demo/` is held to one registered demo entry per module
     * instead (HS2-X1083M, below): a `DemoModule` (HS2-HMVBZW) exports its Demo and Settings.
     */
    const allowlist: Readonly<Record<string, number>> = {};
    const srcRoot = import.meta.dirname;
    function componentCounts(): Record<string, number> {
      const counts: Record<string, number> = {};
      const visit = (directory: string) => {
        for (const entry of readdirSync(directory, { withFileTypes: true })) {
          const path = join(directory, entry.name);
          const name = relative(srcRoot, path).split(sep).join('/');
          if (entry.isDirectory()) {
            if (name !== 'ux-demo') visit(path);
          } else if (name.endsWith('.tsx') && !name.endsWith('.test.tsx')) {
            const count = exportedComponents(path, readFileSync(path, 'utf8')).length;
            if (count > 1) counts[name] = count;
          }
        }
      };
      visit(srcRoot);
      return counts;
    }

    it('detects exported function and arrow components but not constants', () => {
      const fixture = [
        'export function One() { return <div />; }',
        'export const Two = () => <span />;',
        'export const COMMAND_ICONS = { a: 1 };',
        'export function helper() { return 1; }',
        'function Private() { return <i />; }',
      ].join('\n');
      expect(exportedComponents('fixture.tsx', fixture)).toEqual(['One', 'Two']);
    });

    it('allows no new multi-component file and no growth or stale allowlist entry', () => {
      expect(componentCounts()).toEqual(allowlist);
    });

    /** The catalog entry ids a ux-demo module registers through its exported `demoModule` (HS2-HMVBZW). */
    function demoEntryIds(path: string, text: string): string[] {
      const file = ts.createSourceFile(path, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
      for (const statement of file.statements) {
        if (!ts.isVariableStatement(statement)) continue;
        for (const declaration of statement.declarationList.declarations) {
          if (!ts.isIdentifier(declaration.name) || declaration.name.text !== 'demoModule') continue;
          const module = declaration.initializer;
          if (!module || !ts.isObjectLiteralExpression(module)) return [];
          const entries = module.properties.find(
            (property): property is ts.PropertyAssignment =>
              ts.isPropertyAssignment(property) && property.name.getText(file) === 'entries',
          );
          if (!entries || !ts.isObjectLiteralExpression(entries.initializer)) return [];
          return entries.initializer.properties.map((property) =>
            (property.name?.getText(file) ?? '').replace(/^['"]|['"]$/g, ''),
          );
        }
      }
      return [];
    }

    /**
     * HS2-X1083M: a ux-demo module registers one catalog entry (its Demo, Settings and reset).
     * HS2-3QQK5Q split the last multi-entry modules, so no module is exempt: entries that share demo
     * state import it from the module that keeps it and its wiring.
     */

    it('detects the entries a demoModule registers', () => {
      const fixture = [
        'export const demoModule: DemoModule = {',
        "  entries: { 'one-thing': { Demo: One }, two: { Demo: Two, Settings: TwoSettings } },",
        '  wire: wireDemo,',
        '};',
      ].join('\n');
      expect(demoEntryIds('fixture.tsx', fixture)).toEqual(['one-thing', 'two']);
    });

    it('HS2-X1083M registers one demo entry per ux-demo module', () => {
      const counts: Record<string, number> = {};
      const demoRoot = join(srcRoot, 'ux-demo');
      for (const entry of readdirSync(demoRoot, { recursive: true, withFileTypes: true })) {
        if (!entry.isFile() || !entry.name.endsWith('.tsx') || entry.name.endsWith('.test.tsx')) continue;
        const path = join(entry.parentPath, entry.name);
        const count = demoEntryIds(path, readFileSync(path, 'utf8')).length;
        if (count > 1) counts[relative(srcRoot, path).split(sep).join('/')] = count;
      }
      expect(counts).toEqual({});
    });
  });
});
