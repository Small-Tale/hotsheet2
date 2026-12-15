#!/usr/bin/env node
// HS2-7MGYJQ / HS2-5PEWKJ. State/changelog flow adapted from Kerf's release.sh.
// Local preparation creates an annotated tag and stages a draft; only tag CI publishes.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, renameSync, unlinkSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { checkReleasePlatforms, RELEASE_REPOSITORY } from './release-platform-gate.mjs';
import { releaseVersion, versionChanges } from './release-version.mjs';
import { draftReleaseNotes, releaseChangelog } from './release-notes.mjs';
import { assetDigest, verifyReleaseAssets } from './release-artifact-manifest.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';

const RELEASE_FILES = new Set(['release.json', 'package.json', 'package-lock.json', 'Cargo.toml', 'Cargo.lock', 'clients/web/package.json', 'clients/web/package-lock.json', 'clients/web/src-tauri/Cargo.toml', 'clients/web/src-tauri/Cargo.lock', 'clients/web/src-tauri/tauri.conf.json', 'migrator/package.json', 'migrator/package-lock.json', 'CHANGELOG.md']);

export function releaseArguments(argv) {
  const options = {};
  for (let index = 0; index < argv.length; index += 1) {
    const key = argv[index];
    if (!['--beta', '--dry-run', '--skip-checks', '--version', '--notes', '--assets', '--platform-run', '--test-plan'].includes(key) || key in options) throw new Error(`Unknown or repeated release option: ${key}`);
    options[key] = ['--beta', '--dry-run', '--skip-checks'].includes(key) ? true : argv[++index];
    if (!options[key] || String(options[key]).startsWith('--')) throw new Error(`${key} requires a value.`);
  }
  return options;
}

export function nextBeta(base, tags) {
  const parsed = releaseVersion(base);
  if (parsed.prerelease) return parsed;
  let highest = 0;
  for (const tag of tags) {
    try {
      const version = releaseVersion(tag.replace(/^v/, ''));
      if (version.base === base && version.beta !== null) highest = Math.max(highest, version.beta);
    } catch { /* Other product tags do not select this release series. */ }
  }
  return releaseVersion(`${base}-beta.${highest + 1}`);
}

export function releaseMain(argv, { root = process.cwd(), command = execFileSync, log = console.log, now = () => new Date() } = {}) {
  const options = releaseArguments(argv);
  const run = (program, args, extra = {}) => command(program, args, { cwd: root, env: withoutGitRepositoryEnv(process.env), encoding: 'utf8', maxBuffer: 16 * 1024 * 1024, ...extra });
  const git = (...args) => run('git', args).trim();
  const gh = (...args) => run('gh', args).trim();
  const config = JSON.parse(readFileSync(resolve(root, 'release.json'), 'utf8'));
  if (config.repository !== RELEASE_REPOSITORY || config.branch !== 'main') throw new Error('Release configuration must name Small-Tale/hotsheet2 and main.');
  if (git('branch', '--show-current') !== config.branch) throw new Error('Release from a clean main checkout. Keep implementation work on its reviewed branch until integrated.');
  run('gh', ['--version']);
  run('gpg', ['--version']);
  if (!/^(?:[A-Fa-f0-9]{40}|[A-Fa-f0-9]{64})$/.test(config.checksumSigningFingerprint ?? '')) throw new Error('Configure the approved checksum signing fingerprint in release.json before starting a release.');
  if (!existsSync(resolve(root, '.github/workflows/release.yml'))) throw new Error('The tag-triggered release workflow is missing.');
  const remote = git('remote', 'get-url', 'origin');
  if (!/^(?:git@github\.com:|https:\/\/github\.com\/)Small-Tale\/hotsheet2(?:\.git)?$/.test(remote)) throw new Error('origin must be the approved Small-Tale/hotsheet2 GitHub repository.');
  const statePath = resolve(root, git('rev-parse', '--git-path', 'hotsheet-release-state.json'));
  const notesPath = resolve(root, git('rev-parse', '--git-path', 'hotsheet-release-notes.md'));
  const save = (state) => { writeFileSync(`${statePath}.tmp`, `${JSON.stringify(state, null, 2)}\n`, { mode: 0o600 }); renameSync(`${statePath}.tmp`, statePath); };
  let state = existsSync(statePath) ? JSON.parse(readFileSync(statePath, 'utf8')) : null;
  const head = git('rev-parse', 'HEAD');
  if (state && (state.schema !== 1 || state.repository !== RELEASE_REPOSITORY || typeof state.notes !== 'string' || !state.notes.trim())) throw new Error('Invalid release state. Inspect the retained Git-directory state before continuing.');
  if (state && (typeof state.beta !== 'boolean' || !/^[a-f0-9]{40}$/.test(state.base) || !/^[a-f0-9]{40}$/.test(state.commit) || releaseVersion(state.version).tag !== state.tag || releaseVersion(state.version).prerelease !== state.beta || (state.planned_files && (typeof state.planned_files !== 'object' || Array.isArray(state.planned_files) || Object.entries(state.planned_files).some(([path, contents]) => !RELEASE_FILES.has(path) || typeof contents !== 'string'))))) throw new Error('Invalid saved release candidate or prepared file set.');
  if (git('status', '--porcelain')) {
    const dirty = [...git('diff', '--name-only', 'HEAD').split('\n'), ...git('ls-files', '--others', '--exclude-standard').split('\n')].filter(Boolean);
    if (!state?.planned_files || state.beta || state.commit !== head || state.base !== head || dirty.some((path) => !RELEASE_FILES.has(path) || typeof state.planned_files[path] !== 'string' || readFileSync(resolve(root, path), 'utf8') !== state.planned_files[path])) throw new Error('Release refused: commit or set aside unrelated edits; only exact saved release-preparation bytes may resume in a dirty checkout.');
  }
  if (state && Boolean(options['--beta']) !== state.beta) throw new Error('Resume with the same beta/stable mode as the retained release state.');
  if (state && options['--version'] && options['--version'] !== state.version && options['--version'] !== releaseVersion(state.version).base) throw new Error('Resume the saved release version; do not silently replace a partial release.');
  if (state && options['--notes'] && readFileSync(resolve(root, options['--notes']), 'utf8').trim() !== state.notes) throw new Error('Reviewed notes differ from the saved release; inspect the partial operation before changing them.');
  if (state && state.commit !== head) {
    const recovered = state.prepared_tree && git('rev-parse', 'HEAD^{tree}') === state.prepared_tree && git('rev-parse', 'HEAD^') === state.base && git('log', '-1', '--format=%s') === `release: v${state.version}`;
    if (!recovered) throw new Error('HEAD moved away from the saved release candidate. Do not resume against different source.');
    state.commit = head;
    if (!options['--dry-run']) save(state);
  }
  const remoteRefs = git('ls-remote', 'origin', 'refs/heads/main', 'refs/tags/v*').split('\n').filter(Boolean).map((line) => line.split(/\s+/));
  const remoteMain = remoteRefs.find(([, ref]) => ref === 'refs/heads/main')?.[0];
  if (!remoteMain) throw new Error('Cannot establish origin/main. No release changes were made.');
  const tags = [...git('tag', '--list', 'v*').split('\n'), ...remoteRefs.map(([, ref]) => ref.replace('refs/tags/', '').replace(/\^\{\}$/, ''))];
  if (!state) {
    const stale = versionChanges(root, config.version);
    if (stale.size) throw new Error('Version manifests/locks are stale. Run node scripts/release-version.mjs --write, review and commit before releasing.');
    if (head !== remoteMain) throw new Error('Start from the exact published main HEAD. Publish verified ticket work with scripts/push.sh first.');
    const version = options['--beta'] ? nextBeta(options['--version'] ?? config.version, tags) : releaseVersion(options['--version'] ?? config.version);
    if (!options['--beta'] && version.prerelease) throw new Error('Use release:beta for beta versions.');
    if (tags.includes(version.tag)) throw new Error(`${version.tag} already exists. Choose a new version; published tags are never replaced.`);
    let notes = options['--notes'] ? readFileSync(resolve(root, options['--notes']), 'utf8').trim() : '';
    if (!notes) {
      if (options['--dry-run']) throw new Error('Supply --notes <reviewed-file> for a noninteractive dry run.');
      let anchor = '';
      try { anchor = git('describe', '--tags', '--abbrev=0', '--match', 'v*', ...(options['--beta'] ? [] : ['--exclude=*-beta.*'])); } catch { /* First release. */ }
      writeFileSync(notesPath, draftReleaseNotes(root, anchor, { command: (program, args, settings) => command(program, args, settings) }), { mode: 0o600 });
      const editor = process.env.VISUAL || process.env.EDITOR;
      if (!editor || /\s/.test(editor)) throw new Error(`Review ${notesPath}, then rerun with --notes <that-file>. An editor must be a single executable path.`);
      run(editor, [notesPath], { stdio: 'inherit' });
      notes = readFileSync(notesPath, 'utf8').trim();
    }
    if (!notes) throw new Error('Reviewed release notes must not be empty.');
    state = { schema: 1, repository: RELEASE_REPOSITORY, beta: Boolean(options['--beta']), version: version.version, tag: version.tag, base: head, commit: head, notes, prepared_tree: null, local_gate: false };
    if (options['--dry-run']) {
      log(JSON.stringify({ ...state, notes: '(reviewed notes supplied)', dry_run: true, requires: ['local gate', 'exact-SHA full Platforms run', 'verified signed assets', 'annotated tag', 'CI publication'] }, null, 2));
      return 0;
    }
    save(state);
  } else if (options['--dry-run']) {
    log(JSON.stringify({ tag: state.tag, commit: state.commit, dry_run: true, resume: true }, null, 2));
    return 0;
  }
  if (!state.beta && state.commit === state.base) {
    if (!state.planned_files) {
      const versions = versionChanges(root, state.version);
      versions.set('CHANGELOG.md', releaseChangelog(readFileSync(resolve(root, 'CHANGELOG.md'), 'utf8'), state.version, state.notes, now().toISOString().slice(0, 10)));
      // Format in memory before any mutation so an interrupted preparation can resume exact bytes.
      state.planned_files = Object.fromEntries([...versions].map(([path, contents]) => [path, /\.(json|md)$/.test(path) ? run(process.execPath, ['clients/web/node_modules/prettier/bin/prettier.cjs', '--stdin-filepath', path], { input: contents }) : contents]));
      save(state);
    }
    const paths = Object.keys(state.planned_files);
    for (const [path, contents] of Object.entries(state.planned_files)) writeFileSync(resolve(root, path), contents);
    run('git', ['add', '--', ...paths]);
    const preparedTree = git('write-tree');
    if (state.prepared_tree && state.prepared_tree !== preparedTree) throw new Error('Prepared release tree differs from the saved tree.');
    state.prepared_tree = preparedTree;
    save(state);
    run('git', ['commit', '-m', `release: v${state.version}`], { stdio: 'inherit' });
    state.commit = git('rev-parse', 'HEAD');
    save(state);
  }
  if (git('status', '--porcelain') || git('rev-parse', 'HEAD') !== state.commit) throw new Error('Candidate changed during release preparation; no tag was created.');
  if (options['--skip-checks']) log('--skip-checks cannot waive the mandatory local or exact-platform gates.');
  const testPlan = options['--test-plan'] ? ['--test-plan', resolve(root, options['--test-plan'])] : [];
  if (state.local_gate) {
    try { run('bash', ['scripts/check.sh', '--full', '--base', state.base, ...testPlan, '--verify-receipt'], { stdio: 'inherit' }); }
    catch { state.local_gate = false; save(state); }
  }
  if (!state.local_gate) {
    run('bash', ['scripts/check.sh', '--full', '--base', state.base, ...testPlan], { stdio: 'inherit' });
    state.local_gate = true;
    save(state);
  }
  if (remoteMain !== state.commit) {
    if (state.beta || remoteMain !== state.base) throw new Error('origin/main moved; retain this candidate and review integration before resuming.');
    run('bash', ['scripts/push.sh', 'origin', 'HEAD:main', '--standalone', ...['--full', '--base', state.base, ...testPlan].flatMap((arg) => ['--gate-arg', arg])], { stdio: 'inherit' });
  }
  const admission = checkReleasePlatforms(state.commit, { runId: options['--platform-run'], command: (program, args, settings) => command(program, args, { ...settings, cwd: root }) });
  if (!admission.allowed) {
    log(JSON.stringify(admission, null, 2));
    log(`Candidate retained without a tag. Run gh workflow run platforms.yml --ref main -f targets=all, then resume this command with --platform-run <id> after its SHA ${state.commit} passes every target.`);
    return 2;
  }
  if (!options['--assets']) throw new Error(`Candidate is gated. Supply --assets <verified-directory> for ${state.tag} at ${state.commit}; no tag has been created.`);
  const assets = verifyReleaseAssets(resolve(root, options['--assets']), state.version, state.commit, { checksumFingerprint: config.checksumSigningFingerprint, command });
  if (git('ls-remote', 'origin', 'refs/heads/main').split(/\s+/)[0] !== state.commit) throw new Error('main moved before tagging. Retain the candidate and review before resuming.');
  writeFileSync(notesPath, `${state.notes}\n`, { mode: 0o600 });
  let existing;
  try { existing = git('rev-parse', '--verify', `refs/tags/${state.tag}^{commit}`); } catch { /* New annotated tag. */ }
  if (existing) {
    if (existing !== state.commit || git('cat-file', '-t', `refs/tags/${state.tag}`) !== 'tag' || git('for-each-ref', '--format=%(contents)', `refs/tags/${state.tag}`).trim() !== state.notes) throw new Error('Existing tag differs from the saved candidate or notes; never replace it.');
  } else run('git', ['tag', '-a', state.tag, state.commit, '-F', notesPath]);
  run('git', ['push', 'origin', `refs/tags/${state.tag}`], { stdio: 'inherit' });
  const confirmed = git('ls-remote', 'origin', `refs/tags/${state.tag}^{}`).split(/\s+/)[0];
  if (confirmed !== state.commit) throw new Error('Remote annotated tag could not be confirmed; state retained.');
  let draft;
  try { draft = JSON.parse(gh('api', `repos/${RELEASE_REPOSITORY}/releases/tags/${state.tag}`)); }
  catch (error) {
    if (!String(error.stderr ?? error.message).includes('404')) throw error;
    gh('release', 'create', state.tag, '--repo', RELEASE_REPOSITORY, '--draft', '--verify-tag', '--target', state.commit, '--title', `Hot Sheet ${state.version}`, '--notes-file', notesPath, ...(state.beta ? ['--prerelease'] : []));
    draft = JSON.parse(gh('api', `repos/${RELEASE_REPOSITORY}/releases/tags/${state.tag}`));
  }
  if (draft.tag_name !== state.tag || draft.target_commitish !== state.commit || draft.body?.trim() !== state.notes || Boolean(draft.prerelease) !== state.beta) throw new Error('Existing draft does not match the reviewed candidate.');
  if (!draft.draft) {
    if (draft.assets?.length !== assets.length || assets.some((asset) => !draft.assets.some((entry) => entry.name === asset.name && entry.size === asset.size && entry.digest === `sha256:${asset.sha256}`))) throw new Error('Published release differs from the reviewed asset set; no overwrite was attempted.');
    unlinkSync(statePath);
    log(`${state.tag} is already published with the exact reviewed assets. No remote changes made.`);
    return 0;
  }
  for (const asset of assets) {
    const current = assetDigest(resolve(root, options['--assets']), asset.name);
    if (current.sha256 !== asset.sha256 || current.size !== asset.size) throw new Error(`${asset.name}: bytes changed before upload; state retained.`);
    const prior = draft.assets?.find((entry) => entry.name === asset.name);
    if (prior) {
      if (prior.digest !== `sha256:${asset.sha256}` || prior.size !== asset.size) throw new Error(`Existing draft asset ${asset.name} differs or lacks a digest; no overwrite was attempted.`);
    } else gh('release', 'upload', state.tag, resolve(root, options['--assets'], asset.name), '--repo', RELEASE_REPOSITORY);
  }
  const staged = JSON.parse(gh('api', `repos/${RELEASE_REPOSITORY}/releases/tags/${state.tag}`));
  if (!staged.draft || staged.assets?.length !== assets.length || assets.some((asset) => !staged.assets.some((entry) => entry.name === asset.name && entry.size === asset.size && entry.digest === `sha256:${asset.sha256}`))) throw new Error('Draft upload verification failed; state retained.');
  unlinkSync(statePath);
  log(`Staged ${state.tag} at ${state.commit}. Only the tag-triggered CI publisher can make the verified draft public.`);
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { process.exitCode = releaseMain(process.argv.slice(2)); }
  catch (error) { console.error(error.message); process.exitCode = 1; }
}
