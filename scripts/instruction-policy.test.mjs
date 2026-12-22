import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import test from 'node:test';
import { BASELINE_PATH, isProductionRustSource, swallowedResults, unreasonedCounts } from './swallowed-results.mjs';
import { ROOT_TEST_OPTIONS, ROOT_TEST_TIMEOUT_MS } from './root-test-options.mjs';

const read = (name) => readFileSync(new URL(`../${name}`, import.meta.url), 'utf8');

test('HS2-J0T5TF keeps a ten-minute default per test across the test runners', ROOT_TEST_OPTIONS, () => {
  for (const file of ['.config/nextest.toml', 'clients/web/src-tauri/.config/nextest.toml'])
    assert.match(read(file), /slow-timeout = \{ period = "60s", terminate-after = 10 \}/u, file);
  for (const file of ['clients/web/playwright.config.ts', 'spikes/kerf-webawesome/playwright.config.ts'])
    assert.match(read(file), /^  timeout: 10 \* 60_000,/mu, file);
  for (const file of ['clients/web/vitest.config.ts', 'migrator/vitest.config.mjs']) {
    assert.match(read(file), /^    testTimeout: 10 \* 60_000,/mu, file);
    assert.match(read(file), /^    hookTimeout: 10 \* 60_000,/mu, file);
  }
  assert.equal(ROOT_TEST_TIMEOUT_MS, 600_000);
});

test('HS2-QQ9P0P keeps migrator cases on the ten-minute default under host load', ROOT_TEST_OPTIONS, () => {
  // PGlite WASM work in these cases scales with host contention; a short explicit
  // cap (HS2-QQ9P0P measured 2–27 s at load 23–110) turns a busy host into a failure.
  // `0` (no cap, used by the untimed HS2-QEWE82 warmup) stays allowed.
  const dir = new URL('../migrator/test/', import.meta.url);
  const files = readdirSync(dir).filter((name) => name.endsWith('.test.mjs'));
  assert.ok(files.includes('export.test.mjs'));
  for (const file of files) {
    const source = read(`migrator/test/${file}`);
    assert.doesNotMatch(source, /(?:^|\},)[ \t]*[1-9][\d_]*,?[ \t]*\n?[ \t]*\);/mu, `migrator/test/${file}`);
  }
});

test('HS2-C6RZAV bounds migrator subprocess watchdogs by the per-test default', ROOT_TEST_OPTIONS, async () => {
  // Synchronous spawns block Vitest's own deadline, so they keep a hang watchdog; it is the
  // shared per-test default, never a shorter fixed number that a loaded host can exceed.
  const { SUBPROCESS_WATCHDOG_MS, TEST_TIMEOUT_MS } = await import('../migrator/test/subprocess-watchdog.mjs');
  assert.equal(TEST_TIMEOUT_MS, ROOT_TEST_TIMEOUT_MS);
  assert.equal(SUBPROCESS_WATCHDOG_MS, TEST_TIMEOUT_MS);
  const dir = new URL('../migrator/test/', import.meta.url);
  const files = readdirSync(dir).filter((name) => name.endsWith('.mjs'));
  assert.ok(files.includes('offline-engine-archive.mjs'));
  for (const file of files) {
    const source = read(`migrator/test/${file}`);
    assert.doesNotMatch(source, /\btimeout:\s*[\d(]/u, `migrator/test/${file}`);
    for (const [option] of source.matchAll(/\btimeout:\s*[\w.]+/gu))
      assert.equal(option.replace(/\s+/gu, ' '), 'timeout: SUBPROCESS_WATCHDOG_MS', `migrator/test/${file}`);
  }
});

test('HS2-WVN2R3 preserves Node file isolation with independent root test deadlines', ROOT_TEST_OPTIONS, () => {
  for (const file of ['scripts/check-full.sh', 'scripts/gate-plan.mjs', '.github/workflows/ci.yml'])
    assert.doesNotMatch(read(file), /--test-(?:timeout|isolation)\b/u, file);

  const tests = readdirSync(new URL('.', import.meta.url)).filter((name) => name.endsWith('.test.mjs'));
  for (const file of tests) {
    const source = read(`scripts/${file}`);
    assert.match(source, /^import [^\n]+ from ['"]node:test['"];$/mu, file);
    assert.match(source, /^import \{ ROOT_TEST_OPTIONS[^\n]* \} from ['"]\.\/root-test-options\.mjs['"];$/mu, file);
    assert.match(source, /\btest\(\s*[^\n]*,\s*(?:\{\s*\.\.\.)?ROOT_TEST_OPTIONS,/u, file);
  }
});

test('HS2-WVN2R3 applies the root default separately to each case', ROOT_TEST_OPTIONS, (context) => {
  const dir = mkdtempSync(join(tmpdir(), 'hs2-node-deadlines-'));
  context.after(() => rmSync(dir, { recursive: true, force: true }));
  const timeout = 400;
  // Keep the same shared options and shorten only the configured duration.
  const options = read('scripts/root-test-options.mjs').replace(
    /^export const ROOT_TEST_TIMEOUT_MS = [^;]+;$/mu,
    `export const ROOT_TEST_TIMEOUT_MS = ${timeout};`,
  );
  writeFileSync(join(dir, 'root-test-options.mjs'), options);
  const fixture = join(dir, 'probe.test.mjs');
  writeFileSync(
    fixture,
    `import { setTimeout as pause } from 'node:timers/promises';
import test, { it } from 'node:test';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';
for (let i = 1; i <= 3; i++) test('serial case ' + i, ROOT_TEST_OPTIONS, () => pause(180));
test('default deadline', ROOT_TEST_OPTIONS, () => pause(800));
it('explicit deadline', { ...ROOT_TEST_OPTIONS, timeout: 35 }, () => pause(800));
`,
  );

  const env = withoutGitRepositoryEnv(process.env);
  // The fixture needs its own isolated runner, outside the parent's test context.
  delete env.NODE_TEST_CONTEXT;
  delete env.NODE_OPTIONS;
  const probe = spawnSync(process.execPath, ['--test', '--test-reporter=tap', fixture], {
    encoding: 'utf8',
    timeout: 30_000,
    env,
  });
  assert.ifError(probe.error);
  assert.equal(probe.status, 1, probe.stderr);
  assert.match(probe.stdout, /^# pass 3$/mu);
  assert.match(probe.stdout, /^# cancelled 2$/mu);
  assert.match(probe.stdout, /not ok 4 - default deadline[\s\S]*?test timed out after 400ms/u);
  assert.match(probe.stdout, /not ok 5 - explicit deadline[\s\S]*?test timed out after 35ms/u);
  assert.match(probe.stdout, /^  location: '[^\r\n]+[\\/]probe\.test\.mjs:5:1'$/mu);
  assert.match(probe.stdout, /^  location: '[^\r\n]+[\\/]probe\.test\.mjs:6:1'$/mu);
});

test('HS2-A47SCQ keeps one generated instruction owner and the local rule', ROOT_TEST_OPTIONS, () => {
  const agents = read('AGENTS.md');
  const local = read('.rulesync/rules/project-local.md')
    .replace(/^---\n[\s\S]*?\n---\n/, '')
    .trim();

  assert.equal(read('CLAUDE.md'), '@AGENTS.md\n');
  assert.ok(agents.includes(local), 'generated AGENTS.md must contain the reviewed local rule');

  const sections = [...agents.matchAll(/<!-- hotsheet:begin section=([^ ]+) v=(\d+) -->/g)];
  assert.equal(new Set(sections.map((match) => match[1])).size, sections.length);
  for (const [, name] of sections) {
    assert.equal(agents.split(`<!-- hotsheet:end section=${name} -->`).length - 1, 1);
  }
  // HS2-JQAWX6: the selected shared workflow rule carries exactly one instructions-version marker.
  assert.equal((agents.match(/<!-- hotsheet-instructions-version: \d+ -->/g) ?? []).length, 1);
  assert.match(agents, /Push policy: `push-per-batch`/);
  assert.match(agents, /\.agents\/skills\/hotsheet\/SKILL\.md/);
});

test('HS2-5SGJYQ shares the Rulesync owner while keeping guidance sources local', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(JSON.parse(read('.hotsheet2/guidance-owner.json')), {
    owner: 'rulesync',
    schema_version: 1,
  });

  const [, managedIgnore] = read('.gitignore').match(
    /^# >>> Hot Sheet 2 \(managed; edit outside this block\) >>>\n([\s\S]*?)^# <<< Hot Sheet 2 <<</m,
  ) ?? [];
  assert.ok(managedIgnore, 'the managed Hot Sheet ignore block must exist');
  assert.match(managedIgnore, /^\/\.hotsheet2\/\*$/m);
  assert.match(managedIgnore, /^!\/\.hotsheet2\/guidance-owner\.json$/m);
  assert.doesNotMatch(read('.gitignore'), /^!\/\.hotsheet2\/guidance-sources\.json$/m);
});

// HS2-JQAWX6 restored the workflow and UI judgment rules HS2-S2FZFM had dropped. Codex reads them only
// when the project raises `project_doc_max_bytes` above this ceiling; HS2-S2FZFM's 28,000-byte target
// is retired. Raise the ceiling only with a measured, reviewed reason.
const ROOT_INSTRUCTION_CEILING = 40_000;

test('HS2-JQAWX6 selects the essential shared rules inside a measured instruction budget', ROOT_TEST_OPTIONS, () => {
  const agents = read('AGENTS.md');
  const selection = JSON.parse(read('guidance/rulesync/project-selection.json'));
  const bytes = Buffer.byteLength(agents, 'utf8');
  assert.ok(
    bytes < ROOT_INSTRUCTION_CEILING,
    `root AGENTS.md is ${bytes} bytes; ceiling is ${ROOT_INSTRUCTION_CEILING}`,
  );
  for (const rule of [
    'hotsheet-workflow',
    'git-commit-and-push',
    'ui-composition',
    'ui-evaluation',
    'kerf-ui-usage',
    'kerf-ui-interaction-defaults',
  ])
    assert.ok(selection.rules.includes(rule), `${rule} must stay selected`);
  assert.match(agents, /Create tickets for features, bugs, refactors/);
  assert.match(agents, /docs\/29-affected-local-verification\.md/);
  assert.match(agents, /docs\/ui-design-philosophy\.md/);
  assert.match(agents, /docs\/34-development-strategies\.md/);
  assert.match(agents, /Push policy: `push-per-batch`/);
});

test('HS2-5BNWVN keeps the shared provisional gate and local assignment rules', ROOT_TEST_OPTIONS, () => {
  const agents = read('AGENTS.md');
  assert.equal(agents.match(/Provisional dependents \(opt-in\)/g)?.length, 1);
  assert.match(agents, /committed speculation policy.*pending covering gate/);
  assert.match(agents, /Complete only after base confirmation/);
  assert.match(agents, /Use gate events without polling/);
  assert.match(agents, /requires an assignment reservation and honors\s+`speculate:never`/);
  // HS2-AD3CKS: automatic selection follows the speculation policy, as HS2-J77XJA and HS2-XYF4YT shipped.
  assert.match(
    agents,
    /`claim-next` and `plan-dispatch` stay confirmed-only\s+unless the speculation policy is enabled/,
  );
});

test('HS2-DKSN1H installs the selected playbook skills in both tool mirrors', ROOT_TEST_OPTIONS, () => {
  const selection = JSON.parse(read('guidance/rulesync/project-selection.json'));
  assert.deepEqual(selection.skills, ['ui-ux-review', 'security-review', 'feature-health']);
  for (const skill of selection.skills) {
    const claude = read(`.claude/skills/${skill}/SKILL.md`);
    assert.equal(read(`.agents/skills/${skill}/SKILL.md`), claude, `${skill} mirrors must match`);
    assert.match(claude, new RegExp(`^---\\nname: ${skill}\\n`));
  }
});

test('HS2-AETN0N installs the v2 human-request attribution rule in both review skills', ROOT_TEST_OPTIONS, () => {
  for (const dir of ['.claude', '.agents']) {
    const skill = read(`${dir}/skills/ui-ux-review/SKILL.md`).replace(/\s+/g, ' ');
    assert.match(skill, /<!-- ai-playbook:skill name=ui-ux-review v=2 -->/);
    assert.match(
      skill,
      /When a person requested the review \(including intake of their review ticket\), create each finding's ticket with `on_behalf_of: human` \(CLI `--on-behalf-of human`\)/,
    );
    assert.match(skill, /a review nobody requested files plain AI tickets/);
  }
});

test(
  'HS2-5TJNTH points Kerf guidance at the installing package without a fixed grammar version',
  ROOT_TEST_OPTIONS,
  () => {
    const agents = read('AGENTS.md');
    const section = agents
      .split('<!-- hotsheet:begin section=kerf-ui-interaction-defaults v=3 -->')[1]
      ?.split('<!-- hotsheet:end section=kerf-ui-interaction-defaults -->')[0];
    assert.ok(section);
    assert.match(section, /`node_modules\/@kerfjs\/ui\/docs\/interaction-conventions\.md` in the installing package/);
    assert.doesNotMatch(section, /@kerfjs\/ui@/);
  },
);

test(
  'HS2-CXN6NN keeps self-contained feedback requests in the pinned and generated guidance',
  ROOT_TEST_OPTIONS,
  () => {
    for (const file of ['plugins/shared/ticket-driven-work.md', 'AGENTS.md']) {
      const body = read(file);
      assert.match(body, /<!-- hotsheet:begin section=ticket-driven-work v=10 -->/);
      assert.match(body, /Use `feedback_needed` for maintainer `CHOICE`/);
      assert.match(body, /Restate every `CHOICE N: <question>` with all options listed/);
      assert.match(body, /Never cite note IDs\/ULIDs/);
    }
  },
);

test('HS2-XJRJ9Z keeps the reviewed local guidance once in generated instructions', ROOT_TEST_OPTIONS, () => {
  const agents = read('AGENTS.md');
  const local = read('.rulesync/rules/project-local.md')
    .replace(/^---\n[\s\S]*?\n---\n/, '')
    .trim();
  assert.equal(agents.split(local).length - 1, 1);
});

test('HS2-EJ8JTG pins authoritative tier tags and analyzed T2 testing', ROOT_TEST_OPTIONS, () => {
  const local = read('.rulesync/rules/project-local.md');
  const agents = read('AGENTS.md');
  const worker = read('plugins/shared/role-skills/hotsheet-worker.md');
  const integrator = read('plugins/shared/role-skills/hotsheet-integrator.md');
  for (const source of [local, agents]) {
    assert.match(source, /Set exactly one\s+`tier:T0`, `tier:T1`, or `tier:T2` ticket tag/);
    assert.match(source, /T2 has no time cap:/);
    // HS2-6PZCD9: the configured development strategy makes the gate require a reviewed test plan.
    assert.match(source, /`scripts\/check\.sh` requires\s+`--test-plan <reviewed\.json>`/);
    // HS2-ZGS7JP: CI First is the one strategy whose best-effort run needs neither.
    assert.match(source, /T2 also\s+requires `--full` or an analyzed `--t2-stage` selection/);
    assert.match(source, /CI First's\s+budgeted run needs neither flag/);
    assert.match(source, /name deferred\s+checks and the green covering main CI run in the completion note/);
  }
  assert.match(worker, /set the ticket's tier\s+tag when declaring risk/);
  assert.match(worker, /normal gate without profile flags/);
  assert.match(integrator, /verify\s+the worker's analyzed selection for uncapped high-risk work/);
  assert.match(integrator, /Record deferred\s+checks and the covering main CI run in the completion note/);
});

test('HS2-ZQ0VT2 routes a sandboxed worker to a separate clone', ROOT_TEST_OPTIONS, () => {
  const worker = read('plugins/shared/role-skills/hotsheet-worker.md');
  const integrator = read('plugins/shared/role-skills/hotsheet-integrator.md');
  assert.match(worker, /If your sandbox refuses a write to the shared\s+Git directory/);
  assert.match(worker, /do not ask for a bypass: clone the shipping branch into a\s+separate checkout/);
  assert.match(worker, /set its `origin` to the shipping\s+remote's URL/);
  assert.match(integrator, /a prepared checkout is a separate clone whose `origin` is the shipping\s+remote/);
});

test('HS2-353K21 keeps project push timing and generated guidance aligned', ROOT_TEST_OPTIONS, () => {
  const settings = JSON.parse(read('.hotsheet2/settings.json'));
  assert.equal(settings.push_policy, 'push-per-batch');
  assert.match(settings.push_policy_reason, /83–93 daily full CI runs.*251 runner-minutes/);
  assert.equal(settings.development_strategy.default, 'ci-first');

  for (const file of ['.rulesync/rules/project-local.md', 'AGENTS.md']) {
    const source = read(file);
    const declarations = source.match(/^Push policy: .+$/gm);
    assert.equal(declarations?.length, 1, file);
    assert.match(declarations[0], /^Push policy: `push-per-batch` \(HS2-353K21\)/, file);
    assert.match(source, /Hold gated commits until queue\s+drain or 60 minutes after the last main push/);
  }

  for (const [tool, target] of [
    ['claude', '.claude/skills/hotsheet/SKILL.md'],
    ['codex', '.agents/skills/hotsheet/SKILL.md'],
  ]) {
    const template = read(`plugins/${tool}/SKILL.md`);
    const installed = read(target);
    const slot = /(<!-- hotsheet:push-policy:begin -->\n)[\s\S]*?(\n {3}<!-- hotsheet:push-policy:end -->)/g;
    assert.equal(template.match(slot)?.length, 1, tool);
    assert.equal(installed.match(slot)?.length, 1, tool);
    assert.match(installed.match(slot)[0], /Push policy: `push-per-batch`/);
    const normalize = (source) =>
      source.trimEnd().replace(slot, '$1   {{HOTSHEET_PUSH_POLICY}}$2');
    assert.equal(normalize(installed), normalize(template), tool);
  }
});

test('HS2-ZGS7JP the CI First deviation keeps the push protections and attributes red CI', ROOT_TEST_OPTIONS, () => {
  for (const source of [read('.rulesync/rules/project-local.md'), read('AGENTS.md')]) {
    assert.match(
      source,
      /CI First \(HS2-ZGS7JP\) applies only when the resolver reports `ci-first` and\s+`push_without_receipt: true`/,
    );
    assert.match(
      source,
      /without a full-gate receipt but retains a clean\s+checkout, main-writer reservation, fast-forward, and remote confirmation/,
    );
    assert.match(source, /Attribute red CI to tickets since the last\s+green run/);
    assert.match(source, /Other strategies still require the receipt/);
  }
});

test(
  'HS2-8C276F switches to host-only verification during a CI outage and restores the configured strategy',
  ROOT_TEST_OPTIONS,
  () => {
    const docs = read('docs/34-development-strategies.md').split('CI outage fallback (HS2-8C276F)')[1];
    assert.ok(docs);
    const outage = docs.split(/\n\nHS2-ZACTSP/)[0].replace(/\s+/g, ' ');
    assert.match(outage, /CI is unavailable/);
    assert.match(outage, /automatically/);
    assert.match(outage, /(?:host|machine's) OS and architecture/);
    assert.match(outage, /Skip remote CI/);
    assert.match(outage, /non-local platform/);
    assert.match(outage, /cross-target/);
    assert.match(outage, /failed or pending run follows/);
    assert.match(outage, /requires an actual CI\s+run/);
    assert.match(outage, /Resume the configured\s+strategy when CI is available again/);

    // HS2-5TJNTH: the shared workflow now owns generic outage behavior. Each writer retains it,
    // while the project's local rule specifies the actual repository command and gate constraints.
    for (const file of [
      'AGENTS.md',
      ...['claude', 'codex', 'antigravity', 'opencode'].map((tool) => `plugins/${tool}/instructions.md`),
    ]) {
      const shared = read(file).split('Local testing when CI is unavailable (AIP-PHFRK2)')[1];
      assert.ok(shared, `missing shared outage workflow in ${file}`);
      const body = shared.split('\n')[0];
      assert.match(
        body,
        /If CI is unconfigured, disabled, or inaccessible, automatically run affected checks only on the current machine's OS and architecture/,
      );
      assert.match(body, /Skip CI and non-local platforms/);
      assert.match(body, /Record the reason, tested platform, results and skipped coverage/);
      assert.match(body, /Complete after passing local gates and verifying integration and the required push/);
      assert.match(body, /Pending or failed CI follows normal CI rules/);
    }
    for (const file of ['.rulesync/rules/project-local.md', 'AGENTS.md']) {
      const local = read(file).split('CI outage fallback (HS2-8C276F)')[1];
      assert.ok(local, `missing local outage guidance in ${file}`);
      const body = local.split('\n\nTests use')[0].replace(/\s+/g, ' ');
      assert.match(body, /Follow the shared outage workflow/);
      assert.match(body, /Run `scripts\/check\.sh --host-only`, omit cross-target checks/);
      assert.match(body, /waive the CI First time limit/);
      assert.match(body, /Record the exact tree/);
      assert.match(body, /Keep publication safeguards and technical gates requiring actual CI/);
      assert.match(body, /Resume the configured strategy when CI returns/);
    }
  },
);

test('HS2-8XMVEM scopes the normal CI budget and completion evidence to available CI', ROOT_TEST_OPTIONS, () => {
  for (const file of ['.rulesync/rules/project-local.md', 'AGENTS.md']) {
    const source = read(file).replace(/\s+/g, ' ');
    assert.match(
      source,
      /When CI is available, read covering `main` CI with `node scripts\/ci-gate\.mjs status --covers <full-sha>` and name deferred checks and the green covering main CI run in the completion note/,
    );
    assert.match(
      source,
      /CI First \(HS2-ZGS7JP\) applies only when the resolver reports `ci-first` and `push_without_receipt: true`\. When CI is available, run `scripts\/check\.sh` once per ticket within its budget/,
    );
    assert.match(
      source,
      /Follow the shared outage workflow\. Run `scripts\/check\.sh --host-only`, omit cross-target checks/,
    );
  }
});

test('HS2-39D5YS requires an explicit integration record before worker cleanup', ROOT_TEST_OPTIONS, () => {
  const integrator = read('plugins/shared/role-skills/hotsheet-integrator.md');
  assert.match(integrator, /scripts\/integration-record\.mjs/);
  assert.match(integrator, /--ticket\s+@<project-id>\/<connection-id>:<native-id>/);
  assert.match(integrator, /Repeat `--source`\s+and `--shipping`/);
  assert.match(integrator, /before proposing\s+completion or deleting the worker branch/);
  assert.match(integrator, /integration record is durable/);
});

test('HS2-HR3ZX4 finalization invokes guarded worktree cleanup', ROOT_TEST_OPTIONS, () => {
  for (const file of ['plugins/codex/SKILL.md', 'plugins/claude/SKILL.md']) {
    const skill = read(file);
    assert.match(skill, /After green covering main CI, complete the ticket and release its claim/);
    assert.match(skill, /scripts\/verified-worktree-cleanup\.mjs/);
  }
  const integrator = read('plugins/shared/role-skills/hotsheet-integrator.md');
  assert.match(integrator, /Mark the mailbox `done`, then release the claim\./);
  assert.match(integrator, /scripts\/verified-worktree-cleanup\.mjs/);
  assert.match(integrator, /--operation <assignment-id>/);
});

test('HS2-FRTJ8K follows project integrator cleanup before the guarded fallback', ROOT_TEST_OPTIONS, () => {
  const skill = read('plugins/shared/role-skills/hotsheet-integrator.md').replace(/\s+/gu, ' ');
  assert.match(
    skill,
    /follow the project's documented cleanup procedure when it defines one\. Check `AGENTS\.md` and the cleanup adapter's usage for required arguments and proof\./u,
  );
  assert.match(
    skill,
    /required reviewer evidence, gate and read-only inspection steps before executing cleanup \(HS2-FRTJ8K\)\. The standard fallback is `node scripts\/verified-worktree-cleanup\.mjs --project <main-checkout> --store <store> --ticket <slug> --operation <assignment-id> --worktree <worker-path> --shipping <full-main-sha>`\./u,
  );
  assert.match(skill, /integration record is durable before cleanup/u);
  assert.match(skill, /idle status, clean tree, source preservation, exact-tree gate and green covering CI/u);
  assert.match(skill, /On refusal, stop, record the precise reason and retry only after resolving it/u);
});

test('HS2-ZMWV4W uses documented project cleanup before the guarded default', ROOT_TEST_OPTIONS, () => {
  for (const file of [
    'plugins/codex/SKILL.md',
    'plugins/claude/SKILL.md',
    '.agents/skills/hotsheet/SKILL.md',
    '.claude/skills/hotsheet/SKILL.md',
  ]) {
    const skill = read(file).replace(/\s+/gu, ' ');
    assert.match(
      skill,
      /follow the project's documented cleanup procedure when it defines one\. Check `AGENTS\.md` and the cleanup adapter's usage for required arguments and proof\./u,
      file,
    );
    assert.match(
      skill,
      /required reviewer evidence, gate and read-only inspection steps before executing cleanup \(HS2-ZMWV4W\)\. The standard fallback is `node scripts\/verified-worktree-cleanup\.mjs --project <main-checkout> --store <store> --ticket <slug> --worktree <path> --shipping <full-main-sha>`/u,
      file,
    );
    assert.match(
      skill,
      /A refusal leaves the checkout intact\. Record its reason and retry only after resolving it/u,
      file,
    );
  }
});

test('HS2-MFD44D runs notification process transitions on native Windows', ROOT_TEST_OPTIONS, () => {
  // HS2-WSE3FJ: the daily platform workflow's Windows targets run the whole nextest workspace,
  // which includes the hotsheet-notify hs2_mfd44d process regressions.
  const workflow = read('.github/workflows/platforms.yml');
  const start = workflow.indexOf('\n  core:');
  const end = workflow.indexOf('\n  tauri:', start);
  assert.ok(start >= 0 && end > start, 'the core platform job must exist');
  const core = workflow.slice(start, end);
  assert.match(core, /runs-on: \$\{\{ matrix\.runner \}\}/);
  assert.ok(/run: \$\{\{ matrix\.test_wrapper \}\} cargo nextest run --all-features --no-fail-fast\n/.test(core));
  const targets = read('scripts/platform-matrix.mjs');
  assert.match(targets, /runner: 'windows-latest'/);
  assert.match(targets, /runner: 'windows-11-arm'/);
});

test('HS2-F9062F makes effective strategy resolution and precedence executable guidance', ROOT_TEST_OPTIONS, () => {
  const local = read('.rulesync/rules/project-local.md');
  const agents = read('AGENTS.md');
  for (const text of [local, agents]) {
    assert.match(text, /development-strategies/);
    assert.match(text, /development-strategy-resolve/);
    assert.match(text, /User-selected strategy overrides ticket,\s+session, then project strategy/);
    assert.match(text, /never silently waive\s+ticket\/integration verification or green-main promotion/);
    assert.match(text, /An unset project retains the default\s+integration mode and risk-selected checks/);
    assert.match(text, /safe\s+boundary/);
    assert.match(text, /highest-priority `--ticket`\s+override/);
  }
  const roles = ['worker', 'dispatcher', 'integrator'];
  for (const role of roles) {
    const source = read(`plugins/shared/role-skills/hotsheet-${role}.md`);
    const codex = read(`.agents/skills/hotsheet-${role}/SKILL.md`);
    const claude = read(`.claude/skills/hotsheet-${role}/SKILL.md`);
    assert.equal(codex, source);
    assert.equal(claude.replace('allowed-tools: Read, Grep, Glob, Edit, Write, Bash\n', ''), source);
    assert.match(source, /development-strategy-resolve/);
    assert.match(source, /development-strategies/);
    assert.match(source, /--session\s+<strategy-name>/);
    assert.match(source, /--ticket\s+<strategy-name>/);
    assert.match(source, /unconfigured-project/);
    assert.match(source, /mandatory gate/);
    assert.match(source, /safe (ticket |integration )?boundary/);
    assert.match(source, /If (the selected CLI|this CLI|the CLI) lacks the\s+resolver/);
  }
  for (const skill of [
    '.agents/skills/hotsheet/SKILL.md',
    '.claude/skills/hotsheet/SKILL.md',
    'plugins/codex/SKILL.md',
    'plugins/claude/SKILL.md',
  ]) {
    const text = read(skill);
    assert.match(text, /development-strategy-resolve/);
    assert.match(text, /ticket, session, then project/);
    assert.match(text, /unconfigured-project/);
  }
});

test('HS2-Q390N2 pins the explicit standalone fast-push deviation', ROOT_TEST_OPTIONS, () => {
  for (const source of [read('.rulesync/rules/project-local.md'), read('AGENTS.md')]) {
    assert.match(source, /scripts\/push\.sh --standalone\s+--skip-tests/);
    assert.match(
      source,
      /still requires a clean checkout, main-writer reservation,\s+fast-forward, remote SHA confirmation/,
    );
    assert.match(source, /override is unavailable to integrators/);
  }
});

test('HS2-M0ANR4 role skills keep completed side-branch work on merge-pending/<SLUG>', ROOT_TEST_OPTIONS, () => {
  const worker = read('plugins/shared/role-skills/hotsheet-worker.md');
  const integrator = read('plugins/shared/role-skills/hotsheet-integrator.md');
  const dispatcher = read('plugins/shared/role-skills/hotsheet-dispatcher.md');
  assert.match(
    worker,
    /secrets, customer data and machine-local paths, then push the worker\s+branch to `merge-pending\/<SLUG>`/,
  );
  assert.match(worker, /Never rebase or force-push a pushed `merge-pending\/`\s+branch/);
  assert.match(integrator, /fast-forward, merge or\s+cherry-pick/);
  assert.match(integrator, /never rebase\s+or force-push it/);
  assert.match(integrator, /merge-pending-prune --apply/);
  assert.match(dispatcher, /Name the worker's remote branch in\s+the cue: `merge-pending\/<SLUG>`/);
  for (const skill of ['plugins/claude/SKILL.md', 'plugins/codex/SKILL.md']) {
    const text = read(skill);
    assert.match(text, /completes only from a pushed `merge-pending\/<SLUG>` branch/, skill);
    assert.match(text, /merge-pending-prune --apply/, skill);
  }
});

// HS2-FXF07C: "Never commit ... machine-local paths" and "a lint disable carries a reason and a
// ticket slug on the same line, and a policy test caps disables per file" (AGENTS.md Conventions as
// Code, Git Commit and Push). Both scan every tracked file from the repository root.
const repositoryRoot = fileURLToPath(new URL('..', import.meta.url));
const trackedFiles = (...patterns) =>
  execFileSync('git', ['ls-files', '-z', '--', ...patterns], {
    cwd: repositoryRoot,
    env: withoutGitRepositoryEnv(process.env),
    encoding: 'utf8',
    maxBuffer: 1 << 28,
  })
    .split('\0')
    .filter(Boolean);
const trackedText = (file) => {
  let bytes;
  try {
    bytes = readFileSync(join(repositoryRoot, file));
  } catch {
    return null; // A tracked file deleted in the working tree has no content to check.
  }
  return bytes.includes(0) ? null : bytes.toString('utf8');
};

// The headless guidance commit command uses these same patterns and synthetic allowances.
const machinePathPolicy = JSON.parse(read('guidance/machine-path-policy.json'));
const SYNTHETIC_HOME_NAMES = new Map(Object.entries(machinePathPolicy.allowedHomeNames));
const SYNTHETIC_VOLUME_NAMES = new Map(Object.entries(machinePathPolicy.allowedVolumeNames));
const MACHINE_PATH = new RegExp(
  machinePathPolicy.pattern.replace('/home/', `(?<!${machinePathPolicy.homePreviousCharacter})/home/`),
  'g',
);
const machinePathName = (raw) => (raw === '...' ? raw : raw.replace(/[.]+$/, ''));
const machinePath = ([, home, encoded, volume]) => ({
  kind: volume === undefined ? 'home' : 'volume',
  name: machinePathName(home ?? encoded ?? volume),
});

test('HS2-FXF07C tracked files carry no machine-local home or volume paths', ROOT_TEST_OPTIONS, () => {
  const violations = [];
  const used = new Set();
  for (const file of trackedFiles()) {
    const text = trackedText(file);
    if (text === null) continue;
    for (const match of text.matchAll(MACHINE_PATH)) {
      const { kind, name } = machinePath(match);
      if ((kind === 'home' ? SYNTHETIC_HOME_NAMES : SYNTHETIC_VOLUME_NAMES).has(name)) {
        used.add(`${kind}:${name}`);
        continue;
      }
      const line = text.slice(0, match.index).split('\n').length;
      violations.push(`${file}:${line}: ${match[0]}`);
    }
  }
  assert.deepEqual(
    violations,
    [],
    'use a synthetic path (/Users/synthetic/...) or a test output path, or add a reasoned synthetic name',
  );
  for (const [names, kind] of [
    [SYNTHETIC_HOME_NAMES, 'home'],
    [SYNTHETIC_VOLUME_NAMES, 'volume'],
  ]) {
    for (const [name, reason] of names) {
      assert.ok(reason.length > 0, `${kind} ${name} needs a reason`);
      assert.ok(used.has(`${kind}:${name}`), `remove the unused synthetic ${kind} name ${name}`);
    }
  }
});

test('HS2-FXF07C the machine-path scan rejects real-looking paths and accepts synthetic ones', ROOT_TEST_OPTIONS, () => {
  // The probes are assembled at run time so this file never holds the paths it rejects.
  const who = ['j', 'doe'].join('');
  const disk = ['Work', 'Disk'].join('');
  const paths = (text) => [...text.matchAll(MACHINE_PATH)].map(machinePath);
  const home = { kind: 'home', name: who };
  assert.deepEqual(
    paths(`/Users/${who}/src C:\\Users\\${who}\\x C:\\\\Users\\\\${who} D:/Users/${who} /home/${who}/x`),
    [home, home, home, home, home],
  );
  assert.deepEqual(paths(`scratch/-Users-${who}-Projects-app/x`), [home]);
  assert.deepEqual(paths(`file:///Volumes/${disk}/Projects and /Volumes/Scratch.`), [
    { kind: 'volume', name: disk },
    { kind: 'volume', name: 'Scratch' },
  ]);
  assert.deepEqual(paths('per-user/home/project'), []);
  assert.deepEqual(paths(`127.0.0.1:4175/@fs/Users/${who}/file.ts`), [home]);
  assert.equal(SYNTHETIC_HOME_NAMES.has(who), false);
});

// Rust lint suppressions: `#[allow(..)]`, `#[expect(..)]`, their inner `#![..]` forms and
// `#[cfg_attr(.., allow(..))]`. The reason and slug live in `reason = "..."` or a trailing
// same-line comment. The cap is the current per-file maximum; it only decreases.
const RUST_SUPPRESSIONS_PER_FILE = 10;
const SLUG = /\bHS2-[0-9A-Z]{6}\b/;

function rustSuppressions(text) {
  const found = [];
  for (const match of text.matchAll(/#!?\[/g)) {
    let depth = 0;
    let end = match.index + match[0].length - 1;
    for (; end < text.length; end += 1) {
      if (text[end] === '[') depth += 1;
      else if (text[end] === ']' && --depth === 0) break;
    }
    const body = text.slice(match.index + match[0].length, end);
    if (!/^\s*(?:allow|expect)\s*\(/.test(body) && !/^\s*cfg_attr\s*\([\s\S]*\b(?:allow|expect)\s*\(/.test(body)) {
      continue;
    }
    const lineEnd = text.indexOf('\n', end);
    const trailing = text.slice(end + 1, lineEnd === -1 ? text.length : lineEnd);
    const reason = /\breason\s*=\s*"([^"]*)"/.exec(body)?.[1] ?? /^\s*\/\/(.*)$/.exec(trailing)?.[1] ?? '';
    found.push({
      line: text.slice(0, match.index).split('\n').length,
      reasoned: SLUG.test(reason) && reason.replace(SLUG, '').replace(/[\s:()-]/g, '').length > 0,
    });
  }
  return found;
}

test('HS2-FXF07C Rust lint suppressions carry a reason with a ticket slug and stay capped per file', ROOT_TEST_OPTIONS, () => {
  const unreasoned = [];
  const overCap = [];
  for (const file of trackedFiles('*.rs')) {
    // HS2-C9PNCK: a patched crates.io crate under third_party/ stays byte-identical to its
    // published tarball (one upstream fix aside), so its own lint attributes are upstream's.
    if (file.startsWith('third_party/')) continue;
    const text = trackedText(file);
    if (text === null) continue;
    const suppressions = rustSuppressions(text);
    for (const { line, reasoned } of suppressions) {
      if (!reasoned) unreasoned.push(`${file}:${line}`);
    }
    if (suppressions.length > RUST_SUPPRESSIONS_PER_FILE) overCap.push(`${file}: ${suppressions.length}`);
  }
  assert.deepEqual(unreasoned, [], 'add `reason = "HS2-XXXXXX: why"` or a same-line `// HS2-XXXXXX: why`');
  assert.deepEqual(overCap, [], `at most ${RUST_SUPPRESSIONS_PER_FILE} lint suppressions per Rust file`);
});

test('HS2-FXF07C the Rust suppression scan reads every accepted reason form', ROOT_TEST_OPTIONS, () => {
  const reasoned = (source) => rustSuppressions(source).map((entry) => entry.reasoned);
  assert.deepEqual(reasoned('#[allow(dead_code)]\nfn a() {}'), [false]);
  assert.deepEqual(reasoned('#[allow(dead_code)] // HS2-ABC123\nfn a() {}'), [false]);
  assert.deepEqual(reasoned('#[allow(dead_code)] // HS2-ABC123: fixture subset\nfn a() {}'), [true]);
  assert.deepEqual(reasoned('#![allow(\n    dead_code,\n    reason = "HS2-ABC123: subset"\n)]'), [true]);
  assert.deepEqual(reasoned('#[expect(unused, reason = "no slug here")]'), [false]);
  assert.deepEqual(reasoned('#[cfg_attr(unix, allow(dead_code))]\n// HS2-ABC123: next line\n'), [false]);
  assert.deepEqual(reasoned('#[cfg_attr(unix, allow(dead_code))] // HS2-ABC123: Unix only'), [true]);
  assert.deepEqual(reasoned('#[derive(Debug)]\n#[serde(rename_all = "camelCase")]'), []);
});

// HS2-DJ4BX5: the same rule for ESLint. Every `eslint-disable`, `eslint-disable-line` and
// `eslint-disable-next-line` directive (line, block and JSX comment forms) carries a `-- reason`
// naming a ticket slug on the same comment; `eslint-enable` needs none. The cap is the current
// per-file maximum (clients/web/src/features/ai-configuration.tsx and features/ticket-workflows.ts,
// after HS2-CPM8A5 removed runtime.tsx's 21); it only decreases. Unused directives already fail
// lint through `reportUnusedDisableDirectives`.
const ESLINT_DISABLES_PER_FILE = 6;
const ESLINT_SOURCES = ['*.ts', '*.tsx', '*.mts', '*.cts', '*.js', '*.jsx', '*.mjs', '*.cjs'];
const ESLINT_DIRECTIVE = /(?:\/\/|\/\*)[ \t]*(eslint-disable(?:-next-line|-line)?)(?=[\s*]|$)([^\n]*)/g;

function eslintDisables(text) {
  const found = [];
  for (const match of text.matchAll(ESLINT_DIRECTIVE)) {
    // A block comment ends at `*/`; a line comment at the line end.
    const comment = match[0].startsWith('/*') ? match[2].split('*/')[0] : match[2];
    const separator = comment.indexOf(' -- ');
    const reason = separator === -1 ? '' : comment.slice(separator + 4);
    found.push({
      line: text.slice(0, match.index).split('\n').length,
      reasoned: SLUG.test(reason) && reason.replace(SLUG, '').replace(/[\s:().-]/g, '').length > 0,
    });
  }
  return found;
}

test('HS2-DJ4BX5 ESLint disables carry a reason with a ticket slug and stay capped per file', ROOT_TEST_OPTIONS, () => {
  const unreasoned = [];
  const overCap = [];
  for (const file of trackedFiles(...ESLINT_SOURCES)) {
    const text = trackedText(file);
    if (text === null) continue;
    const disables = eslintDisables(text);
    for (const { line, reasoned } of disables) {
      if (!reasoned) unreasoned.push(`${file}:${line}`);
    }
    if (disables.length > ESLINT_DISABLES_PER_FILE) overCap.push(`${file}: ${disables.length}`);
  }
  assert.deepEqual(unreasoned, [], 'end the directive with `-- why (HS2-XXXXXX)`');
  assert.deepEqual(overCap, [], `at most ${ESLINT_DISABLES_PER_FILE} ESLint disables per file`);
});

test('HS2-DJ4BX5 the ESLint disable scan reads every directive form', ROOT_TEST_OPTIONS, () => {
  // Probes are assembled at run time so this file never holds a directive it would reject.
  const d = ['eslint', 'disable'].join('-');
  const reasoned = (source) => eslintDisables(source).map((entry) => entry.reasoned);
  assert.deepEqual(reasoned(`// ${d}-next-line no-alert\nalert(1);`), [false]);
  assert.deepEqual(reasoned(`// ${d}-next-line no-alert -- HS2-ABC123`), [false]);
  assert.deepEqual(reasoned(`// ${d}-next-line no-alert -- no slug here`), [false]);
  assert.deepEqual(reasoned(`// ${d}-next-line no-alert HS2-ABC123 shown to the user`), [false]);
  assert.deepEqual(reasoned(`// ${d}-next-line no-alert -- shown to the user (HS2-ABC123).`), [true]);
  assert.deepEqual(reasoned(`x(); // ${d}-line no-alert -- HS2-ABC123: shown to the user`), [true]);
  assert.deepEqual(reasoned(`/* ${d} no-alert -- fixture (HS2-ABC123) */`), [true]);
  assert.deepEqual(reasoned(`/* ${d} no-alert */ // -- fixture (HS2-ABC123)`), [false]);
  assert.deepEqual(reasoned(`{/* ${d}-next-line no-alert -- fixture (HS2-ABC123) */}`), [true]);
  assert.deepEqual(reasoned(`/* ${d} */`), [false]);
  // Prose and string mentions are not directives; neither is eslint-enable.
  assert.deepEqual(reasoned(`// use an \`${d}\` pair\nconst s = '${d}';\n/${d}/.test(s);`), []);
  assert.deepEqual(reasoned(`/* ${['eslint', 'enable'].join('-')} no-alert */`), []);
});

// HS2-DJ4BX5: "Formatter-ignore comments are banned" (AGENTS.md Conventions as Code). The web lint
// config rejects them in web source; this covers every tracked text file, in each comment syntax.
const PRETTIER_IGNORE = /^[ \t]*(?:\/\/|\/\*|\{\/\*|<!--|#)[ \t]*prettier-ignore\b/gm;

test('HS2-DJ4BX5 no tracked file carries a prettier-ignore directive', ROOT_TEST_OPTIONS, () => {
  const found = [];
  for (const file of trackedFiles()) {
    const text = trackedText(file);
    if (text === null) continue;
    for (const match of text.matchAll(PRETTIER_IGNORE)) {
      found.push(`${file}:${text.slice(0, match.index).split('\n').length}`);
    }
  }
  assert.deepEqual(found, [], 'let the formatter own layout; restructure the code instead');
});

test('HS2-DJ4BX5 the prettier-ignore scan finds directives but not prose', ROOT_TEST_OPTIONS, () => {
  const p = ['prettier', 'ignore'].join('-');
  const hits = (source) => (source.match(PRETTIER_IGNORE) ?? []).length;
  assert.equal(hits(`// ${p}\nconst a = [1,2];`), 1);
  assert.equal(hits(`  /* ${p} */\n{/* ${p} */}\n<!-- ${p} -->\n# ${p}`), 4);
  assert.equal(hits(`// no \`${p}\` escapes\nText about \`// ${p}\` in docs.`), 0);
});

// HS2-59F69Y: every npm script the instructions name, as `npm run <script>` or as the Kerf root
// check's `kerf:check`, exists in the root or web package, so guidance never names a missing gate.
test('HS2-59F69Y names only npm scripts that exist', ROOT_TEST_OPTIONS, () => {
  const agents = read('AGENTS.md');
  const scripts = new Set(
    ['package.json', 'clients/web/package.json'].flatMap((name) => Object.keys(JSON.parse(read(name)).scripts ?? {})),
  );
  const named = new Set([...agents.matchAll(/npm run ([a-z][a-z0-9:._-]*[a-z0-9])/g)].map((match) => match[1]));
  if (agents.includes('`kerf:check`')) named.add('kerf:check');
  assert.ok(named.has('kerf:check'), 'the Kerf root check is named');
  for (const script of named) assert.ok(scripts.has(script), `AGENTS.md names missing npm script ${script}`);
});

// HS2-FW64Z1: the broker protocol module owns the one classification of an "unsupported" reply
// (`Response::is_unsupported_request`), and terminal routes report broker failures through
// `ApiError::terminal_broker` with a stable code instead of a bare 500.
test('HS2-FW64Z1 no Rust caller matches broker reply text or returns an untyped broker 500', ROOT_TEST_OPTIONS, () => {
  const owner = 'crates/hotsheet-terminals/src/broker.rs';
  const textMatch = /starts_with\(\s*"bad request/;
  const untyped = /INTERNAL_SERVER_ERROR,\s*format!\(\s*"broker: /;
  const found = [];
  for (const file of trackedFiles('*.rs')) {
    if (file === owner) continue;
    const text = trackedText(file);
    if (text === null) continue;
    if (textMatch.test(text)) found.push(`${file}: matches broker reply text`);
    if (untyped.test(text)) found.push(`${file}: untyped broker 500`);
  }
  assert.deepEqual(found, [], 'use Response::is_unsupported_request and ApiError::terminal_broker');
});

// HS2-536K1P: a production `let _ = ...;` or `expr.ok();` that throws a failure away logs it or
// carries a reason comment (docs/04 Diagnostics, HS2-PD8NJ6). Files keep at most their baseline
// count of unreasoned discards; a file below its entry must lower it, so the cap only decreases.
test('HS2-536K1P unreasoned discarded results stay at or below the per-file baseline', ROOT_TEST_OPTIONS, () => {
  const baseline = JSON.parse(read(BASELINE_PATH)).files;
  const counts = unreasonedCounts();
  const raised = [];
  const stale = [];
  for (const [file, count] of Object.entries(counts)) {
    if (count > (baseline[file] ?? 0)) raised.push(`${file}: ${baseline[file] ?? 0} -> ${count}`);
  }
  for (const [file, cap] of Object.entries(baseline)) {
    if ((counts[file] ?? 0) < cap) stale.push(`${file}: ${cap} -> ${counts[file] ?? 0}`);
  }
  assert.deepEqual(raised, [], 'log the error or add a same-line `// reason` to each new discard');
  assert.deepEqual(stale, [], 'lower the cap: run `node scripts/swallowed-results.mjs --write`');
});

test('HS2-536K1P the discard scan reads reasons, bindings and test scopes', ROOT_TEST_OPTIONS, () => {
  const reasoned = (source) => swallowedResults(source).map((entry) => entry.reasoned);
  const d = ['let', '_ ='].join(' ');
  assert.deepEqual(reasoned(`fn a() { ${d} tx.send(1); }`), [false]);
  assert.deepEqual(reasoned(`fn a() { ${d} tx.send(1); // receiver may be gone\n}`), [true]);
  assert.deepEqual(reasoned(`fn a() {\n    // best-effort cleanup\n    ${d} fs::remove_file(p);\n}`), [true]);
  assert.deepEqual(reasoned(`fn a() {\n    ${d} thread_start(move || {\n        x();\n    }); // why\n}`), [true]);
  assert.deepEqual(reasoned(`fn a() {\n    ${d} thread_start(move || {\n        x();\n    });\n}`), [false]);
  assert.deepEqual(reasoned(`fn a() -> R { ${d} step()?; Ok(()) }`), []);
  assert.deepEqual(reasoned(`fn a() { ${d} f().inspect_err(|e| tracing::warn!(%e, "x")); }`), [true]);
  assert.deepEqual(reasoned('fn a() { fs::remove_file(p).ok(); }'), [false]);
  assert.deepEqual(reasoned('fn a() {\n    child\n        .kill()\n        .ok();\n}'), [false]);
  assert.deepEqual(reasoned('fn a() { let v = f().ok(); x = g().ok(); return h().ok(); }'), []);
  assert.deepEqual(reasoned(`fn a() {}\n#[cfg(test)]\nmod tests {\n    fn b() { ${d} c(); }\n}`), []);
  assert.deepEqual(reasoned(`#[cfg(not(test))]\nmod live {\n    fn b() { ${d} c(); }\n}`), [false]);
  assert.equal(isProductionRustSource('crates/hotsheet-server/src/watcher.rs'), true);
  for (const path of [
    'crates/hotsheet-server/src/watcher_tests.rs',
    'crates/hotsheet-server/src/routes/tests.rs',
    'crates/hotsheet-server/tests/api.rs',
    'crates/hotsheet-terminals/src/bin/fake_agent.rs',
    'crates/test-support/src/lib.rs',
  ]) {
    assert.equal(isProductionRustSource(path), false, path);
  }
});

// HS2-YND25G: `cargo install` without `--locked` ignores `Cargo.lock` and resolves the newest
// compatible dependencies, so an installed `hotsheet-cli` or `hotsheet-mcp` would not match what CI
// tests. Every `cargo install` command in a tracked file (package scripts, `scripts/`, docs, code
// comments) carries `--locked`. A command ends at a shell separator, a quote, a backtick, a closing
// parenthesis or the end of the line.
const CARGO_INSTALL = /\bcargo install(?![\w-])[^\n&;|`"')]*/g;
const unlockedCargoInstalls = (text) =>
  [...text.matchAll(CARGO_INSTALL)].filter((match) => !/(?:^|\s)--locked(?![\w-])/.test(match[0]));

test('HS2-YND25G every cargo install command uses the committed lockfile', ROOT_TEST_OPTIONS, () => {
  const violations = [];
  for (const file of trackedFiles()) {
    // This file names the command in prose and assembles its rejected probes at run time.
    if (file === 'scripts/instruction-policy.test.mjs') continue;
    const text = trackedText(file);
    if (text === null) continue;
    for (const match of unlockedCargoInstalls(text)) {
      violations.push(`${file}:${text.slice(0, match.index).split('\n').length}: ${match[0].trim()}`);
    }
  }
  assert.deepEqual(violations, [], 'add --locked so installed binaries use the dependency versions CI tests');
});

test('HS2-YND25G the cargo install scan reads each command separately', ROOT_TEST_OPTIONS, () => {
  // Assembled at run time so this file never holds the commands it rejects.
  const install = ['cargo', 'install'].join(' ');
  const hits = (text) => unlockedCargoInstalls(text).map((match) => match[0].trim());
  assert.deepEqual(hits(`${install} --path crates/a --force`), [`${install} --path crates/a --force`]);
  assert.deepEqual(hits(`${install} --locked --path crates/a --force`), []);
  assert.deepEqual(hits(`${install} sccache --locked`), []);
  assert.deepEqual(hits(`${install} --path a --locked && ${install} --path b --force`), [
    `${install} --path b --force`,
  ]);
  assert.deepEqual(hits(`"${install} --path a" --locked`), [`${install} --path a`]);
  assert.deepEqual(hits(`(\`${install} --path\`)`), [`${install} --path`]);
  assert.deepEqual(hits(`${install} --path a --locked-ish`), [`${install} --path a --locked-ish`]);
  assert.deepEqual(hits('Windows without cargo installed; cargo install-update'), []);
});

// HS2-EGKPBP: the declared minimum Rust is the pinned toolchain. With resolver 3 a lower
// `rust-version` holds dependencies back for a compiler nothing builds or tests with.
const RUST_VERSION_MANIFESTS = ['Cargo.toml', 'clients/web/src-tauri/Cargo.toml'];
const majorMinor = (version) => /^(\d+)\.(\d+)/.exec(version)?.slice(1, 3).join('.') ?? null;
const toolchainChannel = (text) => /^\s*channel\s*=\s*"([^"]+)"/m.exec(text)?.[1] ?? null;
const manifestRustVersions = (text) => [...text.matchAll(/^\s*rust-version\s*=\s*"([^"]+)"/gm)].map((m) => m[1]);
const rustVersionMismatches = (toolchainText, manifests) => {
  const pinned = majorMinor(toolchainChannel(toolchainText) ?? '');
  if (!pinned) return ['rust-toolchain.toml: channel is not a pinned major.minor[.patch] version'];
  const mismatches = [];
  for (const [file, text] of Object.entries(manifests)) {
    const declared = manifestRustVersions(text);
    if (!declared.length) mismatches.push(`${file}: declares no rust-version`);
    for (const version of declared) {
      if (majorMinor(version) !== pinned) mismatches.push(`${file}: rust-version ${version} != toolchain ${pinned}`);
    }
  }
  return mismatches;
};

test('HS2-EGKPBP rust-version matches the pinned toolchain channel', ROOT_TEST_OPTIONS, () => {
  const manifests = Object.fromEntries(RUST_VERSION_MANIFESTS.map((file) => [file, read(file)]));
  assert.deepEqual(
    rustVersionMismatches(read('rust-toolchain.toml'), manifests),
    [],
    'bump rust-version to the rust-toolchain.toml major.minor in the same commit',
  );
});

test('HS2-EGKPBP the rust-version check catches a mismatch', ROOT_TEST_OPTIONS, () => {
  const toolchain = '[toolchain]\nchannel = "1.97.0"\n';
  const check = (manifest) => rustVersionMismatches(toolchain, { 'a/Cargo.toml': manifest });
  assert.deepEqual(check('rust-version = "1.97"\n'), []);
  assert.deepEqual(check('rust-version = "1.97.0"\n'), []);
  assert.deepEqual(check('rust-version = "1.89"\n'), ['a/Cargo.toml: rust-version 1.89 != toolchain 1.97']);
  assert.deepEqual(check('rust-version = "1.98"\n'), ['a/Cargo.toml: rust-version 1.98 != toolchain 1.97']);
  assert.deepEqual(check('rust-version.workspace = true\n'), ['a/Cargo.toml: declares no rust-version']);
  assert.deepEqual(rustVersionMismatches('[toolchain]\nchannel = "stable"\n', { 'a/Cargo.toml': '' }), [
    'rust-toolchain.toml: channel is not a pinned major.minor[.patch] version',
  ]);
});

// HS2-TCJ1RE: on Apple Silicon, rustc's default asynchronous unwind tables put every framed
// function in DWARF unwind and pushed large test binaries past ld's 16 MB `__eh_frame` limit.
// The fix is synchronous unwind tables for that target, never hiding the linker's message.
const SILENCED_LINKER_OUTPUT = [/-Wl,-w\b/, /no_compact_unwind/, /linker_messages/, /-Wl,-no_warn/];
const appleSiliconUnwindProblems = (config, manifests) => {
  const problems = [];
  const section = /^\[target\.aarch64-apple-darwin\]\s*$([\s\S]*?)(?=^\[|(?![\s\S]))/m.exec(config)?.[1] ?? '';
  const flags = /^rustflags\s*=\s*\[([^\]]*)\]/m.exec(section)?.[1] ?? '';
  if (!/"-C",\s*"force-unwind-tables=no"/.test(flags)) {
    problems.push('.cargo/config.toml: [target.aarch64-apple-darwin] lacks -C force-unwind-tables=no');
  }
  // Cargo uses target rustflags instead of build.rustflags, so a [build] list would silently drop.
  if (/^\[build\]\s*$[^[]*^rustflags\s*=/m.test(config)) {
    problems.push('.cargo/config.toml: [build] rustflags would be ignored on aarch64-apple-darwin');
  }
  for (const [file, text] of Object.entries({ '.cargo/config.toml': config, ...manifests })) {
    const code = text.replace(/#.*$/gm, '');
    for (const pattern of SILENCED_LINKER_OUTPUT) {
      if (pattern.test(code)) problems.push(`${file}: silences linker output (${pattern.source})`);
    }
  }
  return problems;
};

test('HS2-TCJ1RE fixes Apple Silicon unwind tables instead of silencing the linker', ROOT_TEST_OPTIONS, () => {
  const manifests = Object.fromEntries(
    ['Cargo.toml', 'clients/web/src-tauri/Cargo.toml'].map((file) => [file, read(file)]),
  );
  assert.deepEqual(appleSiliconUnwindProblems(read('.cargo/config.toml'), manifests), []);
});

test('HS2-TCJ1RE the unwind-table check catches a missing flag and a suppression', ROOT_TEST_OPTIONS, () => {
  const good = '[alias]\nx = "y"\n\n[target.aarch64-apple-darwin]\nrustflags = ["-C", "force-unwind-tables=no"]\n';
  assert.deepEqual(appleSiliconUnwindProblems(good, {}), []);
  assert.deepEqual(appleSiliconUnwindProblems('[target.aarch64-apple-darwin]\nrustflags = []\n', {}), [
    '.cargo/config.toml: [target.aarch64-apple-darwin] lacks -C force-unwind-tables=no',
  ]);
  assert.deepEqual(
    appleSiliconUnwindProblems('[target.x86_64-apple-darwin]\nrustflags = ["-C", "force-unwind-tables=no"]\n', {}),
    ['.cargo/config.toml: [target.aarch64-apple-darwin] lacks -C force-unwind-tables=no'],
  );
  assert.deepEqual(appleSiliconUnwindProblems(`${good}\n[build]\nrustflags = ["-C", "x"]\n`, {}), [
    '.cargo/config.toml: [build] rustflags would be ignored on aarch64-apple-darwin',
  ]);
  assert.deepEqual(appleSiliconUnwindProblems(good, { 'Cargo.toml': '[lints.rust]\nlinker_messages = "allow"\n' }), [
    'Cargo.toml: silences linker output (linker_messages)',
  ]);
  assert.deepEqual(
    appleSiliconUnwindProblems(
      good.replace('"force-unwind-tables=no"', '"force-unwind-tables=no", "-C", "link-arg=-Wl,-w"'),
      {},
    ),
    ['.cargo/config.toml: silences linker output (-Wl,-w\\b)'],
  );
  // The explanatory comment may name the rejected options.
  assert.deepEqual(appleSiliconUnwindProblems(`# not -Wl,-no_compact_unwind\n${good}`, {}), []);
});
