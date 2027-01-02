#!/usr/bin/env node
// HS2-Y17V12: build once on the native host, retain final bytes and pending acceptance.
import { execFileSync } from 'node:child_process';
import { closeSync, copyFileSync, cpSync, existsSync, lstatSync, mkdirSync, openSync, readFileSync, readSync, readdirSync, realpathSync, writeFileSync } from 'node:fs';
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { desktopNodeRuntime, desktopTarget } from '../clients/web/scripts/desktop-node-runtime.mjs';
import { assetDigest, expectedReleaseAssets, releaseTargets } from './release-artifact-manifest.mjs';
import { binaryArchitecture, nativeAcceptanceTemplate, nativePrepareInvocation, nativeReleasePlan, verifyAppleDeveloperId } from './release-native.mjs';
import { releaseLicenseInventory } from './release-licenses.mjs';
import { versionChanges } from './release-version.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';

function files(directory) {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => entry.isDirectory() ? files(join(directory, entry.name)) : [join(directory, entry.name)]);
}

export function stageHeadless(root, destination, plan) {
  if (existsSync(destination)) throw new Error('Headless staging destination already exists; preserve prior packages.');
  const bin = join(destination, 'runtime/bin');
  const sources = join(root, 'clients/web/src-tauri');
  const { triple } = desktopTarget(plan.platform, plan.nodeArch);
  mkdirSync(bin, { recursive: true });
  for (const name of ['node', 'hotsheet-server', 'hotsheet-cli', 'hotsheet-migrate', 'hotsheet-mcp']) copyFileSync(join(sources, 'binaries', `${name}-${triple}${plan.extension}`), join(bin, `${name}${plan.extension}`));
  for (const [from, to] of [['ticket-sources', 'runtime/share/hotsheet2/ticket-sources'], ['ai-drives', 'runtime/share/hotsheet2/ai-drives'], ['notifiers', 'runtime/share/hotsheet2/notifiers'], ['claim-backends', 'runtime/share/hotsheet2/claim-backends'], ['migrator', 'migrator'], ['plugins', 'plugins']]) cpSync(join(sources, 'resources', from), join(destination, to), { recursive: true, verbatimSymlinks: true });
  copyFileSync(join(root, 'LICENSE'), join(destination, 'LICENSE'));
  // A copied package-manager link must not point back into the build machine.
  const canonical = realpathSync(destination);
  for (const path of files(destination)) if (lstatSync(path).isSymbolicLink()) {
    const target = relative(canonical, realpathSync(path));
    if (target === '..' || target.startsWith(`..${process.platform === 'win32' ? '\\' : '/'}`) || resolve(canonical, target) !== realpathSync(path)) throw new Error('Headless package contains an external symlink.');
  }
  writeFileSync(join(destination, 'README.txt'), `Hot Sheet ${plan.version} (${plan.target})\n\nAdd this archive's runtime/bin directory to PATH before running hotsheet-cli,\nhotsheet-server, hotsheet-mcp or hotsheet-migrate. Keep runtime, migrator and\nplugins together. Run hotsheet-cli --help for headless setup.\n\nSource identity and acceptance are recorded in release-build.json.\n`);
  return bin;
}

function signingMode(plan) {
  if (plan.os === 'linux') return 'none';
  return plan.signed ? (plan.os === 'macos' ? 'developer-id' : 'authenticode') : 'unsigned';
}

export function buildReleaseArtifacts(argv, { root = process.cwd(), command = execFileSync, environment = process.env, platform = process.platform, arch = process.arch, log = console.log } = {}) {
  const options = {};
  for (let index = 0; index < argv.length; index += 1) {
    const key = argv[index];
    if (!['--version', '--sha', '--output', '--dry-run', '--unsigned'].includes(key) || key in options) throw new Error('Usage: release-artifacts.mjs --version X.Y.Z[-beta.N] --sha <full-sha> --output <new-directory> [--unsigned] [--dry-run]');
    options[key] = ['--dry-run', '--unsigned'].includes(key) ? true : argv[++index];
    if (!options[key] || String(options[key]).startsWith('--')) throw new Error(`${key} requires a value`);
  }
  if (!options['--output'] || !/^[a-f0-9]{40}$/.test(options['--sha'] ?? '')) throw new Error('An output directory and full candidate SHA are required.');
  const config = JSON.parse(readFileSync(join(root, 'release.json'), 'utf8'));
  const unsigned = Boolean(options['--unsigned']);
  const plan = nativeReleasePlan(options['--version'], { platform, arch, environment, config, unsigned });
  // HS2-Y17V12 beta decision: Windows is outside the configured release set until signing is ready.
  const releaseTarget = releaseTargets(config).find((entry) => entry.target === plan.target);
  if (!releaseTarget) throw new Error(`${plan.target} is not in this release's target set (release.json targets).`);
  const sha = options['--sha'];
  // An unsigned local verification build must not pick up an ambient signing identity.
  const buildEnvironment = unsigned ? Object.fromEntries(Object.entries(environment).filter(([name]) => !name.startsWith('APPLE_'))) : environment;
  const output = resolve(root, options['--output']);
  const run = (program, args, extra = {}) => command(program, args, { cwd: root, encoding: 'utf8', maxBuffer: 32 * 1024 * 1024, env: { ...withoutGitRepositoryEnv(buildEnvironment), HOT_SHEET_BUILD_REVISION: sha }, ...extra });
  const git = (...args) => run('git', args).trim();
  if (git('rev-parse', 'HEAD') !== sha || git('status', '--porcelain')) throw new Error('Build from a clean checkout of the exact candidate SHA.');
  if (git('branch', '--show-current') === 'main' || git('rev-parse', '--git-dir') === git('rev-parse', '--git-common-dir')) throw new Error('Use a separate linked artifact worktree, never the shipping checkout.');
  if (existsSync(output)) throw new Error('Output directory already exists. Reuse its verified bytes or choose a new directory.');
  const outputRelative = relative(root, output);
  if (!(isAbsolute(outputRelative) || outputRelative === '..' || outputRelative.startsWith(`..${sep}`))) throw new Error('Keep release output outside the source worktree.');
  const expected = expectedReleaseAssets(plan.version, [releaseTarget]);
  if (options['--dry-run']) { log(JSON.stringify({ version: plan.version, source_sha: sha, target: plan.target, bundle: plan.bundle, signing: signingMode(plan), assets: expected, acceptance: 'pending until verified' }, null, 2)); return 0; }
  const changes = versionChanges(root, plan.version, { artifact: true });
  const tauriPath = 'clients/web/src-tauri/tauri.conf.json';
  const tauri = JSON.parse(changes.get(tauriPath) ?? readFileSync(join(root, tauriPath), 'utf8'));
  tauri.version = plan.tauriVersion;
  if (plan.os === 'windows') tauri.bundle.windows = { ...tauri.bundle.windows, certificateThumbprint: config.windowsCertificateThumbprint, digestAlgorithm: 'sha256', allowDowngrades: false };
  changes.set(tauriPath, `${JSON.stringify(tauri, null, 2)}\n`);
  const originals = new Map([...changes.keys()].map((path) => [path, readFileSync(join(root, path), 'utf8')]));
  mkdirSync(output, { recursive: true });
  const record = { schema: 1, version: plan.version, source_sha: sha, target: plan.target, signing: signingMode(plan), status: 'building', verification: nativeAcceptanceTemplate(plan, sha), assets: [] };
  const recordPath = join(output, 'build-record.json');
  const save = () => writeFileSync(recordPath, `${JSON.stringify(record, null, 2)}\n`);
  save();
  try {
    for (const [path, contents] of changes) writeFileSync(join(root, path), contents);
    const web = join(root, 'clients/web');
    // The inherited login-shell PATH selects the configured Node/npm toolchain.
    const prepare = nativePrepareInvocation(platform, environment);
    run(prepare.file, prepare.args, { cwd: web, stdio: 'inherit' });
    run('cargo', ['build', '--locked', '--manifest-path', 'src-tauri/Cargo.toml', '--release', '-j', '1'], { cwd: web, stdio: 'inherit' });
    run(process.execPath, ['scripts/bundle-desktop.mjs', '--bundles', plan.bundle, '--ci', ...(unsigned ? ['--no-sign'] : [])], { cwd: web, stdio: 'inherit' });
    const bundleRoot = join(web, 'src-tauri/target/release/bundle');
    const installer = expected.find((asset) => asset.role === 'installer');
    const extension = installer.name.slice(installer.name.lastIndexOf('.'));
    const candidates = files(bundleRoot).filter((path) => path.endsWith(extension) && path.includes(plan.tauriVersion));
    if (candidates.length !== 1) throw new Error('Expected one freshly versioned native installer; inspect the retained build output.');
    // HS2-Y17V12 decision: notarization and stapling are the maintainer's release-time step
    // (`npm run release:notarize`); they stay pending here.
    if (plan.os === 'macos' && plan.signed) {
      const app = join(bundleRoot, 'macos/Hot Sheet 2.app');
      run('codesign', ['--verify', '--deep', '--strict', app], { stdio: 'inherit' });
      verifyAppleDeveloperId(app, run);
      run('codesign', ['--verify', '--strict', candidates[0]], { stdio: 'inherit' });
    } else if (plan.os === 'windows') {
      run('signtool', ['verify', '/pa', '/all', candidates[0]], { stdio: 'inherit' });
      record.verification.checks.authenticode = 'passed';
    }
    copyFileSync(candidates[0], join(output, installer.name));
    const stage = join(output, `hotsheet2-${plan.version}-${plan.target}-headless`);
    const bin = stageHeadless(root, stage, plan);
    const executables = files(join(stage, 'runtime')).filter((path) => relative(stage, path).includes(`${sep}bin${sep}`) && !path.endsWith('.json'));
    for (const executable of executables) {
      const fd = openSync(executable, 'r'); const header = Buffer.alloc(4096); let length;
      try { length = readSync(fd, header, 0, header.length, 0); } finally { closeSync(fd); }
      const actual = binaryArchitecture(header.subarray(0, length));
      if (actual.os !== plan.os || actual.arch !== plan.arch) throw new Error('Packaged executable architecture does not match its target.');
      if (plan.os === 'macos' && plan.signed) {
        run('codesign', ['--force', '--sign', environment.APPLE_SIGNING_IDENTITY, '--options', 'runtime', '--timestamp', ...(executable === join(bin, 'node') ? ['--entitlements', join(web, 'src-tauri/Entitlements.plist')] : []), executable], { stdio: 'inherit' });
        verifyAppleDeveloperId(executable, run);
      }
    }
    for (const name of ['hotsheet-cli', 'hotsheet-server', 'hotsheet-migrate', 'hotsheet-mcp']) {
      const value = run(join(bin, `${name}${plan.extension}`), ['--version'], { cwd: stage });
      if (!value.trim().endsWith(` ${plan.version}`)) throw new Error(`${name} does not report the exact release version.`);
    }
    const nodeVersion = run(join(bin, `node${plan.extension}`), ['--version'], { cwd: stage }).trim();
    const nodeLicense = environment.HOTSHEET_DESKTOP_NODE_LICENSE ?? join(dirname(desktopNodeRuntime(environment)), '../LICENSE');
    const cargo = JSON.parse(run('cargo', ['metadata', '--locked', '--format-version', '1']));
    const desktop = JSON.parse(run('cargo', ['metadata', '--locked', '--format-version', '1', '--manifest-path', 'clients/web/src-tauri/Cargo.toml']));
    const inventory = releaseLicenseInventory(root, cargo, desktop, readFileSync(nodeLicense, 'utf8'));
    inventory.packages.find((entry) => entry.name === 'Node.js').version = nodeVersion;
    const licenses = expected.find((asset) => asset.role === 'licenses');
    writeFileSync(join(output, licenses.name), `${JSON.stringify(inventory, null, 2)}\n`);
    copyFileSync(join(output, licenses.name), join(stage, 'THIRD-PARTY-LICENSES.json'));
    writeFileSync(join(stage, 'release-build.json'), `${JSON.stringify({ version: plan.version, source_sha: sha, target: plan.target }, null, 2)}\n`);
    const headless = expected.find((asset) => asset.role === 'headless');
    if (plan.os === 'macos') run('ditto', ['-c', '-k', '--sequesterRsrc', '--keepParent', stage, join(output, headless.name)]);
    else if (plan.os === 'linux') run('tar', ['-czf', join(output, headless.name), '-C', stage, '.']);
    else run('tar', ['-a', '-cf', join(output, headless.name), '-C', stage, '.']);
    record.verification.checks.architecture = 'passed'; record.verification.checks.runtime_version = 'passed';
    if (plan.os === 'macos' && plan.signed) record.verification.checks.developer_id = 'passed';
    record.verification.evidence.push(`build-record.json: native header, executable version${plan.signed ? ' and configured signer' : ''} checks`);
    record.assets = expected.map((asset) => ({ ...asset, ...assetDigest(output, asset.name) }));
    record.status = !plan.signed && plan.os === 'macos' ? 'prepared-unsigned-local-verification' : plan.os === 'macos' ? 'prepared-awaiting-notarization' : 'prepared-awaiting-native-acceptance'; save();
    log(`Prepared ${plan.target} ${plan.version} (${record.signing}). ${plan.os === 'macos' && plan.signed ? 'Notarize with npm run release:notarize; ' : ''}Reuse these bytes; clean install, upgrade, sidecar flow and license acceptance remain pending.`);
    return 0;
  } catch (error) { record.status = 'failed'; save(); throw error; }
  finally {
    const changed = [];
    for (const [path, original] of originals) {
      const current = readFileSync(join(root, path), 'utf8');
      if (current === changes.get(path)) writeFileSync(join(root, path), original);
      else if (current !== original) changed.push(path);
    }
    if (changed.length) throw new Error(`Artifact sources changed concurrently; preserved edits in ${changed.join(', ')}. Restore the recorded candidate manually.`);
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { process.exitCode = buildReleaseArtifacts(process.argv.slice(2)); }
  catch (error) { console.error(error.message); process.exitCode = 1; }
}
