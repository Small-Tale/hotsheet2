import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, relative, resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import config from '../playwright.config';
import { BRIDGE_OWNER_FILE } from '../scripts/playwright-bridge-home.mjs';
import { projectTab } from '../tests/open-mocked-project';

it('HS2-J0T5TF prevents new fixed Playwright waits', () => {
  // HS2-35MB8R owns converting the remaining fixed waits. Lower the ceiling as they are removed.
  const legacyWaits: Record<string, number> = {
    'announcer.spec.ts': 4,
    'bulk-status-sequencing.spec.ts': 2,
    'change-poll-mux.spec.ts': 2,
    'change-stream-worker.spec.ts': 4,
    'client-update-notice.spec.ts': 2,
    'compatibility.spec.ts': 3,
    'dev-latency.spec.ts': 1,
    'development-strategy-settings.spec.ts': 3,
    'host-restart-session-recovery.spec.ts': 1,
    'idle-cost.spec.ts': 1,
    'markdown-click-edit.spec.ts': 3,
    'milestones.spec.ts': 2,
    'mobile-layout.spec.ts': 3,
    'mobile-project-close.spec.ts': 3,
    'project-sidebar-state.spec.ts': 3,
    'project-startup.spec.ts': 4,
    'project-tab-warm-cache.spec.ts': 6,
    'providers.spec.ts': 172,
    'saved-views.spec.ts': 4,
    'search-scope.spec.ts': 3,
    'staged-main-cadence.spec.ts': 2,
    'systems.spec.ts': 2,
    'terminal-clipboard.spec.ts': 6,
    'terminal-drawer-bounds.spec.ts': 1,
    'terminal-feedback.spec.ts': 5,
    'terminal-liveness.spec.ts': 3,
    'terminal-size-authority.spec.ts': 1,
    'ticket-close.spec.ts': 1,
    'ticket-edit-sequencing.spec.ts': 11,
    'ticket-editor-autosave-transitions.spec.ts': 9,
    'ticket-reader-stack.spec.ts': 9,
    'touch-field-font.spec.ts': 2,
    'typing-latency-profile.spec.ts': 26,
    'ux-demo.spec.ts': 9,
    'webkit-memory.spec.ts': 3,
    'worker-availability.spec.ts': 4,
    'worker-native-lifecycle.spec.ts': 4,
  };
  const tests = new URL('../tests/', import.meta.url);
  for (const name of readdirSync(tests, { recursive: true, encoding: 'utf8' })) {
    if (!/\.(?:spec|test)\.[cm]?[jt]sx?$/u.test(name)) continue;
    const source = readFileSync(new URL(name, tests), 'utf8');
    const waits = source.match(/\.waitForTimeout\s*\(/gu)?.length ?? 0;
    expect(waits, name).toBeLessThanOrEqual(legacyWaits[name] ?? 0);
  }
});

describe('Playwright output isolation (HS2-ZJJ4K6)', () => {
  it('rotates browser artifacts only under the generated directory excluded from UI doctor traversal', () => {
    expect(config.outputDir).toBe('target/playwright-test-results');
  });

  it('keeps visual capture paths portable and prepares their nested folders (HS2-SRGAH3)', () => {
    const tests = new URL('../tests/', import.meta.url);
    for (const name of readdirSync(tests).filter((name) => name.endsWith('.spec.ts')))
      expect(readFileSync(new URL(name, tests), 'utf8'), name).not.toContain('/private/tmp/');
    expect(existsSync(new URL('../target/visual-captures/claude/', import.meta.url))).toBe(true);
    expect(existsSync(new URL('../target/visual-captures/claude-501/', import.meta.url))).toBe(true);
  });

  it('HS2-2ZE24K keeps the live-server suites portable to the Linux CI job', () => {
    // CI's live-server-suites job runs these on Linux: no macOS temp path, and the checkout's own CLI, not PATH's.
    for (const name of [
      'remote-auth-server-integration.test.ts',
      'remote-auth-lifecycle-integration.test.ts',
      'checkouts-server-integration.test.ts',
      'migration-server-integration.test.ts',
    ]) {
      const source = readFileSync(new URL(name, import.meta.url), 'utf8');
      expect(source, name).not.toContain('/private/tmp/');
      expect(source, name).not.toMatch(/['"]hotsheet-(cli|server|migrate)['"]\s*,\s*\[/u);
      expect(source, name).not.toMatch(/\?\?\s*['"]hotsheet-(cli|server|migrate)['"]/u);
    }
  });
});

describe('Playwright web server ownership (HS2-BJ00D1)', () => {
  it('waits on its own server identity and never reuses another run’s server', () => {
    const server = Array.isArray(config.webServer) ? config.webServer[0] : config.webServer;
    expect(server?.reuseExistingServer).toBe(false);
    const id = server?.env?.HOTSHEET_WEB_TEST_SERVER_ID;
    expect(id).toMatch(/^[0-9a-f-]{36}$/u);
    expect(server?.url).toBe(`${config.use?.baseURL}/__hotsheet-test-server/${id}`);
  });
});

describe('Playwright web server lifetime (HS2-F6F8MA)', () => {
  it('binds the detached Vite group to the runner through the owned launcher’s stdin', () => {
    const server = Array.isArray(config.webServer) ? config.webServer[0] : config.webServer;
    // A runner ended by SIGTERM or SIGKILL skips Playwright's teardown; stdin EOF must stop Vite.
    // `exec` keeps the launcher the group leader under any POSIX `sh -c`, including dash.
    expect(server?.command).toMatch(
      /^(exec )?node scripts\/owned-server\.mjs --exit-on-stdin-eof -- node node_modules\/vite\/bin\/vite\.js /u,
    );
    expect(server?.command.startsWith('exec ')).toBe(process.platform !== 'win32');
  });

  it('HS2-KKB66R gives the detached bootstrap the Unix Vite owner sentinel', () => {
    const server = Array.isArray(config.webServer) ? config.webServer[0] : config.webServer;
    expect(server?.env?.HOTSHEET_TEST_SERVER_OWNER_PID).toBe(process.platform === 'win32' ? undefined : 'host');
  });

  it('HS2-69PZNK makes every bridge-started server refuse host launchers on every platform', () => {
    const server = Array.isArray(config.webServer) ? config.webServer[0] : config.webServer;
    expect(server?.env?.HOTSHEET_TEST_REFUSE_HOST_LAUNCHERS).toBe('1');
    // The real-ticket fixture starts its own servers; they refuse the same launchers.
    const fixture = readFileSync(resolve(import.meta.dirname, '../tests/real-ticket-server.ts'), 'utf8');
    expect(fixture).toContain("HOTSHEET_TEST_REFUSE_HOST_LAUNCHERS: '1',");
  });
});

describe('Playwright bridge home isolation (HS2-9NB1KA)', () => {
  it('gives the dev bridge its own Hot Sheet homes, never the developer real ones', () => {
    const server = Array.isArray(config.webServer) ? config.webServer[0] : config.webServer;
    const home = server?.env?.HOTSHEET_HOME,
      legacy = server?.env?.HOTSHEET_LEGACY_HOME;
    for (const directory of [home, legacy]) {
      expect(directory).toBeTruthy();
      expect(resolve(directory!).startsWith(resolve(tmpdir()))).toBe(true);
      expect(existsSync(directory!)).toBe(true);
    }
    expect(home).not.toBe(legacy);
    expect(home).not.toBe(resolve(homedir(), '.hotsheet2'));
    expect(legacy).not.toBe(resolve(homedir(), '.hotsheet'));
  });

  it('HS2-14BRKF tells the bridge it serves a test run and fails the run on leaked setup output', () => {
    const server = Array.isArray(config.webServer) ? config.webServer[0] : config.webServer;
    // The bridge refuses repository project roots only while this id is set (src/test-project-root-guard.ts).
    expect(server?.env?.HOTSHEET_WEB_TEST_SERVER_ID).toBeTruthy();
    expect(config.globalSetup).toBe('./scripts/setup-output-leak-guard.mjs');
    expect(existsSync(new URL(`../${config.globalSetup as string}`, import.meta.url))).toBe(true);
  });

  it('HS2-X22F1Q records the bridge home owner before exposing the web server config', () => {
    const server = Array.isArray(config.webServer) ? config.webServer[0] : config.webServer;
    const home = server?.env?.HOTSHEET_HOME;
    expect(home).toBeTruthy();
    const marker: unknown = JSON.parse(readFileSync(resolve(home!, BRIDGE_OWNER_FILE), 'utf8'));
    expect(marker).toEqual({
      pid: process.pid,
      directories: [server!.env!.HOTSHEET_VITE_CACHE_DIR, home, server!.env!.HOTSHEET_LEGACY_HOME],
    });
  });
});

describe('Playwright native keychain isolation (HS2-XTQHPK)', () => {
  it('denies the OS keychain to the runner, its workers, and the dev bridge they spawn', () => {
    // The config sets it on process.env before the web server and workers start, so both inherit it.
    expect(process.env.HOTSHEET_NATIVE_SECRETS).toBe('deny');
  });
});

describe('mocked project open waits for the ticket list (HS2-GDBK53)', () => {
  it('opens mocked projects through openMockedProject, except where a test holds the list read', () => {
    const tests = new URL('../tests/', import.meta.url),
      raw =
        /(?<!\/\/ HS2-GDBK53:[^\n]*\n[ \t]*)await (\w+)\.getByRole\('button', \{ name: 'Open Project' \}\)\.click\(\);\s*await \1\.getByRole\('button', \{ name: 'Local Project' \}\)\.click\(\);\s*await \1\.getByRole\('button', \{ name: 'Open Project', exact: true \}\)\.last\(\)\.click\(\);/;
    const offenders = readdirSync(tests)
      .filter((name) => name.endsWith('.spec.ts'))
      .filter((name) => raw.test(readFileSync(new URL(name, tests), 'utf8')));
    expect(offenders).toEqual([]);
  });
});

describe('project tabs are found by name, not by their full label (HS2-YGSYJT)', () => {
  it('locates page-level project tabs through projectTab, never by exact accessible name', () => {
    // A project tab's accessible name carries its work counts ("drafts 1 Up Next ticket"), so an
    // exact-name match stops finding it once its project gains work. Scoped tab lists (the inspector,
    // the terminal drawer, a pending tab's own name) may still match exactly.
    const tests = new URL('../tests/', import.meta.url),
      exact = /\bpage\.getByRole\(\s*'tab',\s*\{\s*name: [^,}]+,\s*exact: true\s*\}\)/u;
    const offenders = readdirSync(tests)
      .filter((name) => name.endsWith('.ts'))
      .filter((name) => exact.test(readFileSync(new URL(name, tests), 'utf8')));
    expect(offenders).toEqual([]);
  });

  it('matches a project name before its counts and nothing longer', () => {
    let used: { name?: unknown } = {};
    const scope = {
      getByRole: (_role: string, options: { name?: unknown }) => {
        used = options;
        return {};
      },
    } as unknown as Parameters<typeof projectTab>[0];
    const pattern = (project: string) => {
      projectTab(scope, project);
      return used.name as RegExp;
    };
    expect(pattern('drafts').test('drafts')).toBe(true);
    expect(pattern('drafts').test('drafts 1 Up Next ticket')).toBe(true);
    expect(pattern('drafts').test('drafts-old')).toBe(false);
    expect(pattern('other').test('other-project')).toBe(false);
    expect(pattern('a.b').test('axb')).toBe(false);
  });
});

/**
 * A loaded host can hold an actionable control's click for seconds while the app stays idle
 * (HS2-8DPRAB), so an action capped below the test budget fails for the host, not the app. An action
 * timeout under the budget must sit under a `Sub-budget action cap (HS2-4DCFMG): <reason>` comment
 * naming the retry, probe or latency requirement it bounds.
 */
const ACTION_CAP =
  /\.(click|dblclick|tap|check|uncheck|setChecked|hover|focus|fill|press|dragTo|selectOption)\(\s*(?:[^(){}]*,\s*)?\{[^{}]*?\btimeout\s*:\s*([0-9_]+)[^{}]*\}/gu;
const CAP_REASON = /\/\/ Sub-budget action cap \(HS2-4DCFMG\): \S/u;

function uncommentedActionCaps(source: string, budget: number): number[] {
  const lines = source.split('\n'),
    offenders: number[] = [];
  for (const match of source.matchAll(ACTION_CAP)) {
    if (Number(match[2].replaceAll('_', '')) >= budget) continue;
    const line = source.slice(0, match.index).split('\n').length;
    if (!lines.slice(Math.max(0, line - 6), line).some((text) => CAP_REASON.test(text))) offenders.push(line);
  }
  return offenders;
}

describe('proxying specs stop without waiting on route invocations (HS2-4GR8VH)', () => {
  it('hs2_4gr8vh_no_unroute_all_wait in tests/', () => {
    // A request the page cancels while its handler proxies it leaves `route.fulfill` and
    // `route.abort` both refused as already handled, and Playwright never settles that invocation,
    // so `unrouteAll({ behavior: 'wait' })` holds teardown until the test times out.
    const tests = new URL('../tests/', import.meta.url);
    const offenders = readdirSync(tests)
      .filter((name) => name.endsWith('.ts'))
      .filter((name) => /unrouteAll\(\s*\{\s*behavior:\s*'wait'/u.test(readFileSync(new URL(name, tests), 'utf8')));
    expect(offenders).toEqual([]);
  });
});

/**
 * A motion that ends early is cancelled, and a cancelled animation rejects `finished` with
 * AbortError. Kerf ends a dialog's enter motion on a timer that can cancel the animation, so
 * waiting on a bare `finished` inside `Promise.all` makes the test fail at random (HS2-BJ4H04).
 * Specs wait with `waitForSettledMotion`, or with `finished.catch(...)` or `Promise.allSettled`.
 */
const BARE_FINISHED_WAIT = /Promise\.all\([^;]*?=>\s*\w+\.finished\s*\)/su;

describe('animation waits tolerate a cancelled motion (HS2-BJ4H04)', () => {
  it('hs2_bj4h04_no_bare_animation_finished_wait in tests/', () => {
    const tests = new URL('../tests/', import.meta.url);
    const offenders = readdirSync(tests)
      .filter((name) => name.endsWith('.ts'))
      .filter((name) => BARE_FINISHED_WAIT.test(readFileSync(new URL(name, tests), 'utf8')));
    expect(offenders).toEqual([]);
  });

  it('hs2_bj4h04_detector flags a bare finished wait and accepts a tolerant one', () => {
    expect(BARE_FINISHED_WAIT.test('Promise.all(node.getAnimations().map((animation) => animation.finished))')).toBe(
      true,
    );
    expect(
      BARE_FINISHED_WAIT.test('Promise.all(node.getAnimations().map((item) => item.finished.catch(() => undefined)))'),
    ).toBe(false);
    expect(BARE_FINISHED_WAIT.test('Promise.allSettled(found.map((animation) => animation.finished))')).toBe(false);
  });
});

describe('Playwright action caps stay within the test budget (HS2-4DCFMG)', () => {
  it('hs2_4dcfmg_no_uncommented_sub_budget_action_caps in tests/', () => {
    const tests = new URL('../tests/', import.meta.url),
      budget = config.timeout!;
    expect(budget).toBe(10 * 60_000);
    const offenders = readdirSync(tests)
      .filter((name) => name.endsWith('.ts'))
      .flatMap((name) =>
        uncommentedActionCaps(readFileSync(new URL(name, tests), 'utf8'), budget).map((line) => `${name}:${line}`),
      );
    expect(offenders).toEqual([]);
  });

  it('hs2_4dcfmg_detector flags a bare cap and accepts a named reason or the budget', () => {
    expect(uncommentedActionCaps('await a.click({ timeout: 10_000 });', 60_000)).toEqual([1]);
    expect(uncommentedActionCaps('await a\n  .click({ trial: true, timeout: 2_000 });', 60_000)).toEqual([2]);
    expect(uncommentedActionCaps("await a.fill('x', { timeout: 3_000 });", 60_000)).toEqual([1]);
    expect(uncommentedActionCaps('await a.click({ timeout: 60_000 });', 60_000)).toEqual([]);
    expect(uncommentedActionCaps('await a.click();', 60_000)).toEqual([]);
    expect(
      uncommentedActionCaps(
        '// Sub-budget action cap (HS2-4DCFMG): bounds one toPass attempt.\nawait a.click({ timeout: 3_000 });',
        60_000,
      ),
    ).toEqual([]);
    // A marker without a reason does not count.
    expect(
      uncommentedActionCaps('// Sub-budget action cap (HS2-4DCFMG):\nawait a.click({ timeout: 3_000 });', 60_000),
    ).toEqual([2]);
  });
});

/**
 * Value imports reachable from a Playwright file. Playwright loads specs in Node, where a `.css`
 * import is a syntax error that fails collection of every shard, so a pure module a spec reaches
 * must never import a component's stylesheet (HS2-YCYXQ3: `workspace-ticket-sort.ts` imported the
 * workspace header and so `workspace-header.css`).
 */
function stylesheetChain(start: string): string[] | undefined {
  const parents = new Map<string, string | undefined>([[start, undefined]]);
  const queue = [start];
  const importPattern = /^\s*(?:import|export)\s+(?!type\b)(?:[^'";]*?\sfrom\s+)?['"](\.[^'"]+)['"]/gmu;
  for (let file = queue.shift(); file !== undefined; file = queue.shift()) {
    const source = readFileSync(file, 'utf8');
    for (const [, specifier] of source.matchAll(importPattern)) {
      const base = resolve(dirname(file), specifier);
      const target = [base, `${base}.ts`, `${base}.tsx`, `${base}.mjs`, `${base}.js`].find(
        (candidate) => existsSync(candidate) && !candidate.endsWith('/') && /\.\w+$/u.test(candidate),
      );
      if (!target || parents.has(target)) continue;
      parents.set(target, file);
      if (target.endsWith('.css')) {
        const chain = [target];
        for (let link: string | undefined = file; link; link = parents.get(link)) chain.push(link);
        return chain;
      }
      queue.push(target);
    }
  }
  return undefined;
}

describe('Playwright specs load in Node (HS2-YCYXQ3)', () => {
  it('hs2_ycyxq3_no_playwright_file_reaches_a_stylesheet', () => {
    const tests = resolve(new URL('../tests/', import.meta.url).pathname);
    const root = resolve(tests, '..');
    const chains = readdirSync(tests)
      .filter((name) => /\.(?:ts|mjs)$/u.test(name))
      .flatMap((name) => {
        const chain = stylesheetChain(resolve(tests, name));
        return chain ? [chain.map((file) => relative(root, file)).join(' <- ')] : [];
      });
    expect(chains).toEqual([]);
  });

  it('detects a stylesheet behind a pure module', () => {
    const chain = stylesheetChain(resolve(new URL('./components/workspace-controls.tsx', import.meta.url).pathname));
    expect(chain?.[0]).toMatch(/workspace-header\.css$/u);
  });
});

/**
 * Playwright's WebKit reports a Macintosh user agent on every host, so the app binds Cmd
 * (`isAppleShortcutPlatform`) while `ControlOrMeta` follows the test host and sends Control on the Linux
 * CI runner (HS2-5YZBPA, after HS2-KFKE5D and HS2-Z974RD). A spec WebKit runs presses app chords and
 * modified clicks with `appCommandModifier(page)`. The one allowance is a native text-editing chord in a
 * text field, which does follow the host OS, under a
 * `// Native text editing (HS2-5YZBPA): <reason>` comment on that line or the three before it.
 */
const HOST_COMMAND_MODIFIER = /['"`]ControlOrMeta(\+[^'"`]*|)['"`]/gu;
const NATIVE_TEXT_CHORD = /^\+(?:Shift\+)?[acvxyz]$/iu;
const NATIVE_TEXT_REASON = /\/\/ Native text editing \(HS2-5YZBPA\): \S/u;

function hostCommandChords(source: string): number[] {
  const lines = source.split('\n'),
    offenders: number[] = [];
  lines.forEach((text, index) => {
    if (/^\s*(?:\/\/|\*|\/\*)/u.test(text)) return;
    for (const match of text.matchAll(HOST_COMMAND_MODIFIER)) {
      const native =
        NATIVE_TEXT_CHORD.test(match[1]) &&
        lines.slice(Math.max(0, index - 3), index + 1).some((line) => NATIVE_TEXT_REASON.test(line));
      if (!native) offenders.push(index + 1);
    }
  });
  return offenders;
}

/** Test files WebKit runs: the package's `--browser=webkit` commands, `@ci-webkit` tests, and own launches. */
function webkitRunTestFiles(): string[] {
  const tests = new URL('../tests/', import.meta.url);
  const { scripts } = JSON.parse(readFileSync(new URL('../package.json', import.meta.url), 'utf8')) as {
    scripts: Record<string, string>;
  };
  const listed = new Set(
    Object.values(scripts)
      .filter((command) => /--browser[= ](?:webkit|all)\b/u.test(command))
      .flatMap((command) => [...command.matchAll(/tests\/([\w.-]+\.ts)\b/gu)].map((match) => match[1])),
  );
  return readdirSync(tests)
    .filter((name) => name.endsWith('.ts'))
    .filter(
      (name) =>
        listed.has(name) ||
        /@ci-webkit\b|\bwebkit\.launch\(|\bmanualWebKit\.launch\(|browserName:\s*'webkit'/u.test(
          readFileSync(new URL(name, tests), 'utf8'),
        ),
    );
}

describe('WebKit specs press app chords with the app platform modifier (HS2-5YZBPA)', () => {
  it('hs2_5yzbpa_no_host_command_modifier_in_webkit_specs', () => {
    const files = webkitRunTestFiles();
    expect(files).toEqual(expect.arrayContaining(['providers.spec.ts', 'ticket-groups.spec.ts', 'jobs.spec.ts']));
    const tests = new URL('../tests/', import.meta.url);
    const offenders = files.flatMap((name) =>
      hostCommandChords(readFileSync(new URL(name, tests), 'utf8')).map((line) => `${name}:${line}`),
    );
    expect(offenders).toEqual([]);
  });

  it('hs2_5yzbpa_detector flags app chords and modified clicks and accepts a marked native edit', () => {
    expect(hostCommandChords("await page.keyboard.press('ControlOrMeta+k');")).toEqual([1]);
    expect(hostCommandChords('await page.keyboard.press(`ControlOrMeta+Shift+z`);')).toEqual([1]);
    expect(hostCommandChords("await row.click({ modifiers: ['ControlOrMeta'] });")).toEqual([1]);
    expect(hostCommandChords("async function click(modifiers: ('Shift' | 'ControlOrMeta')[]) {}")).toEqual([1]);
    expect(hostCommandChords('await page.keyboard.press(`${await appCommandModifier(page)}+z`);')).toEqual([]);
    expect(hostCommandChords('// `ControlOrMeta` follows the host, not the user agent.')).toEqual([]);
    const marked = '// Native text editing (HS2-5YZBPA): select-all in the field follows the host OS.\n';
    expect(hostCommandChords(`${marked}await query.press('ControlOrMeta+A');`)).toEqual([]);
    // A native chord needs the marker, and the marker never covers an app chord or a click.
    expect(hostCommandChords("await query.press('ControlOrMeta+A');")).toEqual([1]);
    expect(hostCommandChords(`${marked}await page.keyboard.press('ControlOrMeta+k');`)).toEqual([2]);
    expect(hostCommandChords(`${marked}await row.click({ modifiers: ['ControlOrMeta'] });`)).toEqual([2]);
    // A marker without a reason does not count.
    expect(hostCommandChords("// Native text editing (HS2-5YZBPA):\nawait query.press('ControlOrMeta+c');")).toEqual([
      2,
    ]);
  });

  it('hs2_5yzbpa_one_app_platform_check in tests/', () => {
    // Specs read the app's platform through `appCommandModifier`, never a local copy of its user-agent test.
    const tests = new URL('../tests/', import.meta.url);
    const copies = readdirSync(tests)
      .filter((name) => name.endsWith('.ts') && name !== 'engine-input.ts')
      .filter((name) => /macintosh\|mac os/iu.test(readFileSync(new URL(name, tests), 'utf8')));
    expect(copies).toEqual([]);
  });
});
