import { readdirSync, readFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import {
  AI_TOOL_PROBES_ENV,
  HOST_HEALTH_SAMPLER_ENV,
  isolateAiToolProbes,
  isolateHostHealthSampler,
  isolateHostLaunchers,
  isolateLaunchedSession,
  isolateMachineHome,
  isolateNativeSecrets,
  LAUNCHED_SESSION_ENV,
  MACHINE_HOME_ENV,
  NATIVE_SECRETS_ENV,
  REFUSE_HOST_LAUNCHERS_ENV,
} from './test-ai-tool-isolation.mjs';

describe('HS2-34QFBQ machine-home isolation', () => {
  it('runs every worker under one per-run temporary machine home, never the real one', () => {
    const names = Object.keys(MACHINE_HOME_ENV);
    const root = dirname(resolve(process.env.HOTSHEET_HOME ?? ''));
    expect(resolve(process.env.HOTSHEET_HOME ?? '')).not.toBe(resolve(homedir(), '.hotsheet2'));
    expect(resolve(process.env.HOTSHEET_LEGACY_HOME ?? '')).not.toBe(resolve(homedir(), '.hotsheet'));
    expect(root.startsWith(resolve(tmpdir(), 'hotsheet-vitest-home-'))).toBe(true);
    for (const name of names) expect(process.env[name], name).toBe(join(root, MACHINE_HOME_ENV[name]));
  });

  it('overrides an inherited real home and leaves other variables alone', () => {
    const env = { PATH: '/usr/bin', HOTSHEET_HOME: join(homedir(), '.hotsheet2') };
    expect(isolateMachineHome('/run', env)).toEqual({
      PATH: '/usr/bin',
      HOTSHEET_HOME: join('/run', 'hotsheet-home'),
      HOTSHEET_LEGACY_HOME: join('/run', 'hotsheet-legacy-home'),
      HOTSHEET_CACHE_DIR: join('/run', 'hotsheet-cache'),
      HOTSHEET_CLAUDE_USER_CONFIG: join('/run', 'claude-user-config', '.claude.json'),
      HOTSHEET_LAUNCH_AGENTS_DIR: join('/run', 'launch-agents'),
      HOTSHEET_SCREENSAVER_HOME: join('/run', 'screensaver-home'),
    });
  });
});

describe('HS2-F6R2HQ AI-tool probe isolation', () => {
  it('runs every worker with installed AI-tool probes off', () => {
    expect(process.env[AI_TOOL_PROBES_ENV]).toBe('off');
  });

  it('turns probes off in a given environment without touching other variables', () => {
    const env = { PATH: '/usr/bin', [AI_TOOL_PROBES_ENV]: 'on' };
    expect(isolateAiToolProbes(env)).toEqual({ PATH: '/usr/bin', [AI_TOOL_PROBES_ENV]: 'off' });
  });
});

describe('HS2-DTAVQA host health sampler isolation', () => {
  it('runs every worker with the host health sampler off', () => {
    expect(process.env[HOST_HEALTH_SAMPLER_ENV]).toBe('off');
  });

  it('turns the sampler off in a given environment without touching other variables', () => {
    const env = { PATH: '/usr/bin' };
    expect(isolateHostHealthSampler(env)).toEqual({ PATH: '/usr/bin', [HOST_HEALTH_SAMPLER_ENV]: 'off' });
  });
});

describe('HS2-XTQHPK native keychain isolation', () => {
  it('runs every worker, and every server or CLI it spawns, with the OS keychain denied', () => {
    expect(process.env[NATIVE_SECRETS_ENV]).toBe('deny');
  });

  it('only ever sets the refusing value', () => {
    const env = { PATH: '/usr/bin', [NATIVE_SECRETS_ENV]: 'allow' };
    expect(isolateNativeSecrets(env)).toEqual({ PATH: '/usr/bin', [NATIVE_SECRETS_ENV]: 'deny' });
  });
});

describe('HS2-KDVHN5 launched-session isolation', () => {
  it('runs every worker without an inherited server route or terminal and actor identity', () => {
    for (const name of LAUNCHED_SESSION_ENV) expect(process.env[name], name).toBeUndefined();
  });

  it('removes every launched-session variable and leaves the others alone', () => {
    const env = {
      PATH: '/usr/bin',
      HOTSHEET_HOME: '/run/home',
      ...Object.fromEntries(LAUNCHED_SESSION_ENV.map((name) => [name, 'inherited'])),
    };
    expect(isolateLaunchedSession(env)).toEqual({ PATH: '/usr/bin', HOTSHEET_HOME: '/run/home' });
  });

  it('HS2-62M866 isolates the named native launch proof and profile context from fixtures', () => {
    const cargo = readFileSync(new URL('../../../.cargo/config.toml', import.meta.url), 'utf8');
    for (const name of [
      'HOTSHEET_NATIVE_PROFILE_ALIAS',
      'HOTSHEET_NATIVE_PROFILE_GENERATION',
      'HOTSHEET_NATIVE_PROFILE_TOKEN',
      'HOTSHEET_NATIVE_PROFILE_DIRECTORY',
    ]) {
      expect(LAUNCHED_SESSION_ENV).toContain(name);
      expect(cargo).toContain(`${name} = { value = "", force = true }`);
    }
  });

  it('is applied by both runner configs and the local gate before anything starts', () => {
    const source = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
    for (const config of ['../vitest.config.ts', '../playwright.config.ts'])
      expect(source(config), config).toMatch(/^isolateLaunchedSession\(\);$/m);
    const gate = source('../../../scripts/check.sh');
    const unset = gate.match(/^unset ([^]*?)\n(?!\s)/m)?.[1] ?? '';
    for (const name of LAUNCHED_SESSION_ENV) expect(unset.split(/[\s\\]+/), name).toContain(name);
    expect(gate.indexOf('unset ')).toBeLessThan(gate.indexOf('exec '));
  });
});

describe('HS2-VDQTJ8 every test-started server refuses host launchers', () => {
  const repoRoot = resolve(import.meta.dirname, '../../..');
  const source = (path) => readFileSync(resolve(repoRoot, path), 'utf8');
  const marks = (text) => /^\s*isolateHostLaunchers\(\);$/m.test(text);

  it('runs every worker, and every server or CLI it spawns, with the HS2-69PZNK switch on', () => {
    expect(process.env[REFUSE_HOST_LAUNCHERS_ENV]).toBe('1');
  });

  it('only ever sets the refusing value', () => {
    const env = { PATH: '/usr/bin', [REFUSE_HOST_LAUNCHERS_ENV]: '0' };
    expect(isolateHostLaunchers(env)).toEqual({ PATH: '/usr/bin', [REFUSE_HOST_LAUNCHERS_ENV]: '1' });
  });

  it('names the variable the server reads', () => {
    expect(source('crates/hotsheet-server/src/host_launch_guard.rs')).toContain(
      `pub const REFUSE_HOST_LAUNCHERS_ENV: &str = "${REFUSE_HOST_LAUNCHERS_ENV}";`,
    );
  });

  it('is applied by both runner configs before workers start and forced for every Rust test process', () => {
    for (const config of ['clients/web/vitest.config.ts', 'clients/web/playwright.config.ts'])
      expect(source(config), config).toMatch(/^isolateHostLaunchers\(\);$/m);
    // Cargo and nextest give every test binary, and every server or CLI it spawns, the switch on
    // all platforms. Only the server binary's `main.rs` reads it, so in-process tests are unaffected.
    expect(source('.cargo/config.toml')).toMatch(
      /^HOTSHEET_TEST_REFUSE_HOST_LAUNCHERS = \{ value = "1", force = true \}$/m,
    );
  });

  // A source that starts a process and names a way to start a Hot Sheet server: the local host
  // bundle, stable-dev, the server binary, or the in-process dev app and real-ticket fixtures.
  const PROCESS_LAUNCH = /\b(spawn|spawnSync|execFile|execFileAsync|execFileSync)\b/;
  const SERVER_LAUNCH =
    /dist-host\/local-host|stable-dev\.mjs|\bdev:hot\b|HOTSHEET_SERVER_BIN|cargoDebugBinary\([^)]*'hotsheet-server'|target\/debug\/hotsheet-server|\bcreateDevApp\(|\brealTicketServer\(/;
  const launchesServer = (text) => PROCESS_LAUNCH.test(text) && SERVER_LAUNCH.test(text);
  /** Flagged sources that do not start a test server themselves, with the reason. */
  const NOT_TEST_SERVER_LAUNCHERS = {
    'clients/web/src/local-host.ts': 'the host itself; each test launcher marks the environment it inherits',
    'clients/web/src/project-bridge.ts': 'the bridge itself; each test launcher marks the environment it inherits',
    'clients/web/scripts/vitest-build-binaries.mjs': 'builds the binaries and runs only the capability probe',
    'clients/web/scripts/alternate-revision-fixture.mjs':
      'HS2-GBNYX0: builds binaries and runs only capability/revision probes; its unit test pins the probe arguments',
  };
  // Vitest suites and Playwright specs and fixtures run under a runner config pinned above.
  const runnerCovered = (path) =>
    /^clients\/web\/(src|scripts)\/.*\.test\.(ts|mjs)$/.test(path) || path.startsWith('clients/web/tests/');

  it('is set by every other test-side launcher of a server', () => {
    const roots = ['clients/web/scripts', 'clients/web/tests', 'clients/web/src', 'scripts'];
    const flagged = roots.flatMap((root) =>
      readdirSync(resolve(repoRoot, root), { recursive: true })
        .map((entry) => `${root}/${String(entry).replaceAll('\\', '/')}`)
        .filter((path) => /\.(m?js|ts)$/.test(path) && !path.includes('node_modules'))
        .filter((path) => launchesServer(source(path))),
    );
    const unmarked = flagged.filter(
      (path) => !runnerCovered(path) && !(path in NOT_TEST_SERVER_LAUNCHERS) && !marks(source(path)),
    );
    expect(unmarked).toEqual([]);
    // The standalone launchers found today, so the detector cannot silently stop matching them.
    expect(flagged).toEqual(
      expect.arrayContaining([
        'clients/web/scripts/change-stream-worker-profile.mjs',
        'clients/web/scripts/desktop-host-smoke.mjs',
        'clients/web/scripts/live-claude-permission.mjs',
        'clients/web/scripts/scale-stress.mjs',
      ]),
    );
    // An exemption whose file no longer matches is removed, not kept.
    for (const path of Object.keys(NOT_TEST_SERVER_LAUNCHERS)) expect(flagged, path).toContain(path);
  });

  it('rejects a standalone launcher without the switch', () => {
    const launcher = "const host = spawn(process.execPath, ['dist-host/local-host.js']);";
    expect(launchesServer(launcher)).toBe(true);
    expect(marks(launcher)).toBe(false);
    expect(marks(`isolateHostLaunchers();\n${launcher}`)).toBe(true);
    expect(runnerCovered('clients/web/scripts/new-profile.mjs')).toBe(false);
  });
});
