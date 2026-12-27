import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join, parse, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { afterEach, describe, expect, it } from 'vitest';

import { cargoDebugBinary, cargoExecutableName } from './cargo-debug-binary.mjs';
import {
  BINARY_SUITE_POLL_TIMEOUT_MS,
  BINARY_SUITES,
  launchesTestBinaries,
  NOT_BINARY_SUITES,
} from './vitest-binary-suites.mjs';
import {
  binariesAreFresh,
  BUILD_INPUTS,
  buildDecision,
  newestInputMtime,
  TEST_BINARIES,
} from './vitest-build-binaries.mjs';

const webRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const repoRoot = resolve(webRoot, '../..');

/** An in-memory tree: path → mtime (files) or a nested object (directories). */
function fakeFs(tree) {
  const lookup = (path) => {
    let node = tree;
    for (const part of path.slice(parse(path).root.length).split(/[\\/]/).filter(Boolean)) {
      if (node === undefined || typeof node === 'number') return undefined;
      node = node[part];
    }
    return node;
  };
  return {
    statSync(path) {
      const node = lookup(path);
      if (node === undefined) throw Object.assign(new Error(`ENOENT ${path}`), { code: 'ENOENT' });
      return typeof node === 'number'
        ? { isDirectory: () => false, mtimeMs: node }
        : { isDirectory: () => true, mtimeMs: 0 };
    },
    readdirSync: (path) => Object.keys(lookup(path)),
  };
}

const binaries = (mtime, platform = process.platform) =>
  Object.fromEntries(TEST_BINARIES.map((name) => [cargoExecutableName(name, platform), mtime]));

const inspectBinaries = (tree, options = {}) =>
  binariesAreFresh('/repo', { environment: {}, fs: fakeFs(tree), ...options });

describe('fresh-binary detection (HS2-3PX1E4)', () => {
  const tree = (overrides = {}) => ({
    repo: {
      'Cargo.toml': 10,
      'Cargo.lock': 20,
      crates: { a: { src: { 'lib.rs': 50 }, target: { 'huge.o': 999 } } },
      plugins: { shared: { 'testing.md': 40 } },
      target: { debug: binaries(100) },
      ...overrides,
    },
  });

  it('finds the newest build input and ignores target and node_modules', () => {
    expect(newestInputMtime('/repo', BUILD_INPUTS, fakeFs(tree()))).toBe(50);
    expect(newestInputMtime('/repo', ['missing'], fakeFs(tree()))).toBe(Infinity);
  });

  it('skips the build only when every binary is newer than every input', () => {
    expect(inspectBinaries(tree())).toBe(true);
    const edited = tree({ plugins: { shared: { 'testing.md': 150 } } });
    expect(inspectBinaries(edited)).toBe(false);
    const oneStale = tree({ target: { debug: { ...binaries(100), [cargoExecutableName('hotsheet-migrate')]: 30 } } });
    expect(inspectBinaries(oneStale)).toBe(false);
    const missing = tree({ target: { debug: { [cargoExecutableName('hotsheet-cli')]: 100 } } });
    expect(inspectBinaries(missing)).toBe(false);
  });

  it('requires the matching Windows .exe artifacts and rejects stale companions (HS2-NRYAXT)', () => {
    const windows = tree({ target: { debug: binaries(100, 'win32') } });
    expect(inspectBinaries(windows, { platform: 'win32' })).toBe(true);
    expect(inspectBinaries(windows, { platform: 'linux' })).toBe(false);
    const stale = tree({ target: { debug: { ...binaries(100, 'win32'), 'hotsheet-migrate.exe': 20 } } });
    expect(inspectBinaries(stale, { platform: 'win32' })).toBe(false);
  });

  it('selects current checkout executables on Windows without changing Unix names (HS2-NRYAXT)', () => {
    const root = resolve('synthetic-repo');
    for (const name of TEST_BINARIES) {
      expect(cargoDebugBinary(root, name, {}, 'win32')).toBe(resolve(root, 'target/debug', `${name}.exe`));
      expect(cargoDebugBinary(root, name, {}, 'linux')).toBe(resolve(root, 'target/debug', name));
    }
  });

  it('HS2-0XGJ5K checks only the configured absolute or checkout-relative target', () => {
    const targets = { ...tree({ 'relative build': { debug: binaries(10) } }), elsewhere: { debug: binaries(100) } };
    expect(inspectBinaries(targets, { environment: { CARGO_TARGET_DIR: 'relative build' } })).toBe(false);
    expect(inspectBinaries(targets, { environment: { CARGO_TARGET_DIR: '/elsewhere' } })).toBe(true);
    expect(inspectBinaries(targets, { environment: { CARGO_TARGET_DIR: ' ' } })).toBe(true);
  });

  it('lets HOTSHEET_VITEST_BUILD force or skip the build', () => {
    expect(buildDecision({}, () => true)).toBe('skip');
    expect(buildDecision({}, () => false)).toBe('build');
    expect(buildDecision({ HOTSHEET_VITEST_BUILD: 'always' }, () => true)).toBe('build');
    expect(buildDecision({ HOTSHEET_VITEST_BUILD: 'skip' }, () => false)).toBe('skip');
    expect(() => buildDecision({ HOTSHEET_VITEST_BUILD: 'sometimes' }, () => true)).toThrow(/auto, always, or skip/);
  });
});

describe('binary suite list (HS2-3PX1E4)', () => {
  const testFiles = (dir) =>
    readdirSync(join(webRoot, dir), { recursive: true })
      .filter((file) => /\.test\.(ts|mjs)$/.test(file))
      .map((file) => `${dir}/${file}`);

  it('lists every test file that launches a real binary', () => {
    const launching = [...testFiles('src'), ...testFiles('scripts')].filter(
      (file) => !(file in NOT_BINARY_SUITES) && launchesTestBinaries(readFileSync(join(webRoot, file), 'utf8')),
    );
    expect(launching.filter((file) => !BINARY_SUITES.includes(file))).toEqual([]);
  });

  it('names only files that exist', () => {
    for (const file of [...BINARY_SUITES, ...Object.keys(NOT_BINARY_SUITES)])
      expect(existsSync(join(webRoot, file)), file).toBe(true);
  });

  it('HS2-H438BK gives the binaries project a load-tolerant expect.poll bound', () => {
    expect(BINARY_SUITE_POLL_TIMEOUT_MS).toBeGreaterThanOrEqual(10_000);
    const config = readFileSync(join(webRoot, 'vitest.config.ts'), 'utf8');
    const start = config.indexOf("name: 'binaries'");
    const project = config.slice(start, config.indexOf('sequence:', start));
    expect(project).toContain('expect: { poll: { timeout: BINARY_SUITE_POLL_TIMEOUT_MS } }');
  });

  it('detects a launch only alongside a binary reference', () => {
    expect(launchesTestBinaries("spawn(resolve(root, 'target/debug/hotsheet-cli'))")).toBe(true);
    expect(launchesTestBinaries("spawn(cargoDebugBinary(root, 'hotsheet-cli'))")).toBe(true);
    expect(launchesTestBinaries("expect(path).toBe('/repo/target/debug/hotsheet-cli')")).toBe(false);
    expect(launchesTestBinaries("spawn('ls')")).toBe(false);
  });
});

describe('Vitest runs the cargo build only for binary suites (HS2-3PX1E4)', () => {
  let scratch;
  afterEach(() => rmSync(scratch, { recursive: true, force: true }));

  // Runs the real Vitest CLI on this package's config with a recording fake `cargo` first on
  // PATH, forcing the build so freshness cannot hide whether the setup ran. `-t` matches no
  // test, so selected files are collected but their bodies (and any real binaries) never run.
  function vitestCargoCalls(file) {
    scratch = mkdtempSync(join(tmpdir(), 'hs2-vitest-build-'));
    const marker = join(scratch, 'cargo-calls');
    const target = join(scratch, 'target');
    mkdirSync(join(target, 'debug'), { recursive: true });
    if (process.platform === 'win32') {
      // A .cmd wrapper cannot be launched by Node's spawnSync on Windows. Compile one tiny
      // native fixture that records cargo arguments or reports isolated capabilities.
      const source = join(scratch, 'fixture.rs'),
        executable = join(scratch, 'cargo.exe');
      writeFileSync(
        source,
        String.raw`
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("build") {
        let target = std::env::var("CARGO_TARGET_DIR").unwrap();
        std::fs::write(std::env::var("HS2_FAKE_CARGO_MARKER").unwrap(), format!("{}\n{}\n", args.join(" "), target)).unwrap();
    } else {
        println!("{}", r#"{"isolated_permission_vault":true,"isolated_native_credentials":true}"#);
    }
}
`,
      );
      const compiled = spawnSync('rustc', [source, '-o', executable], { encoding: 'utf8' });
      expect(compiled.status, compiled.stdout + compiled.stderr).toBe(0);
      for (const name of ['hotsheet-server', 'hotsheet-cli'])
        copyFileSync(executable, join(target, 'debug', cargoExecutableName(name)));
    } else {
      const server = join(target, 'debug/hotsheet-server');
      writeFileSync(
        server,
        `#!/bin/sh\necho '{"isolated_permission_vault":true,"isolated_native_credentials":true}'\n`,
      );
      chmodSync(server, 0o755);
      writeFileSync(join(target, 'debug/hotsheet-cli'), readFileSync(server));
      chmodSync(join(target, 'debug/hotsheet-cli'), 0o755);
      writeFileSync(
        join(scratch, 'cargo'),
        '#!/bin/sh\nprintf "%s\\n%s\\n" "$*" "$CARGO_TARGET_DIR" >> "$HS2_FAKE_CARGO_MARKER"\n',
      );
      chmodSync(join(scratch, 'cargo'), 0o755);
    }
    const result = spawnSync(
      process.execPath,
      [
        join(webRoot, 'node_modules/vitest/vitest.mjs'),
        'run',
        file,
        '-t',
        '^no test has this name$',
        '--passWithNoTests',
      ],
      {
        cwd: webRoot,
        encoding: 'utf8',
        env: {
          ...process.env,
          PATH: `${scratch}${delimiter}${process.env.PATH}`,
          HS2_FAKE_CARGO_MARKER: marker,
          HOTSHEET_VITEST_BUILD: 'always',
          CARGO_TARGET_DIR: relative(repoRoot, target),
        },
      },
    );
    expect(result.status, result.stdout + result.stderr).toBe(0);
    const calls = existsSync(marker) ? readFileSync(marker, 'utf8').trimEnd().split('\n') : [];
    return { calls, target };
  }

  it('skips cargo when no selected file needs the binaries', () => {
    expect(vitestCargoCalls('scripts/remify-css.test.mjs').calls).toEqual([]);
  }, 60_000);

  it('builds once before a binary suite runs', () => {
    const { calls, target } = vitestCargoCalls('scripts/real-ticket-server-owner.e2e.test.mjs');
    expect(calls).toEqual([
      expect.stringMatching(
        /^build --manifest-path .*Cargo\.toml -p hotsheet-cli -p hotsheet-server -p hotsheet-terminals --bins --features hotsheet-aitools\/test-permission-vault$/,
      ),
      target,
    ]);
  }, 60_000);
});
