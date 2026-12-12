// HS2-55MWQ9: candidate edges are explanatory; HS2-DAA8AB closed without promoting them (CI First).
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { edgePreview, edgePreviewForRepo, rustConsumersFromMetadata, rustPrivateBodyOnly } from './gate-edge-plan.mjs';
import { parseCheckScript, plan } from './gate-plan.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const rustPath = 'crates/hotsheet-cli/src/broken_pipe.rs';
const webPath = 'clients/web/src/trailing-task-internal.ts';
const fullStages = parseCheckScript(readFileSync(join(root, 'scripts/check-full.sh'), 'utf8'));

function cargoMetadataFixture(extraPackages = []) {
  const packages = [
    { id: 'local:cli', name: 'hotsheet-cli', dependencies: [] },
    {
      id: 'local:server',
      name: 'hotsheet-server',
      dependencies: [
        { name: 'hotsheet-cli', kind: null },
        { name: 'serde', kind: null },
      ],
    },
    {
      id: 'local:mcp',
      name: 'hotsheet-mcp',
      dependencies: [
        { name: 'hotsheet-server', kind: null },
        { name: 'hotsheet-dev-only', kind: 'dev' },
      ],
    },
    ...extraPackages,
  ];
  return { workspace_members: packages.map(({ id }) => id), packages };
}

test('HS2-A9KKS6 validates the declared Cargo graph in smaller and larger workspaces', ROOT_TEST_OPTIONS, () => {
  const small = cargoMetadataFixture();
  small.packages.push({ id: 'registry:serde', name: 'serde', dependencies: [] });
  assert.deepEqual(rustConsumersFromMetadata(small, 'hotsheet-cli'), [
    'hotsheet-cli',
    'hotsheet-mcp',
    'hotsheet-server',
  ]);

  const extraPackages = Array.from({ length: 18 }, (_, index) => ({
    id: `local:extra-${index}`,
    name: `hotsheet-extra-${index}`,
    dependencies: index === 17 ? [{ name: 'hotsheet-mcp', kind: null }] : [],
  }));
  const large = cargoMetadataFixture(extraPackages);
  assert.deepEqual(rustConsumersFromMetadata(large, 'hotsheet-cli'), [
    'hotsheet-cli',
    'hotsheet-extra-17',
    'hotsheet-mcp',
    'hotsheet-server',
  ]);
});

test('HS2-A9KKS6 refuses missing, duplicate and dangling Cargo graph records', ROOT_TEST_OPTIONS, () => {
  const cases = [
    ['missing lists', {}],
    [
      'duplicate member',
      { ...cargoMetadataFixture(), workspace_members: ['local:cli', 'local:server', 'local:server'] },
    ],
    ['invalid member ID', { ...cargoMetadataFixture(), workspace_members: ['local:cli', 'local:server', null] }],
  ];
  const changes = [
    ['missing package', (graph) => graph.packages.pop()],
    ['duplicate package ID replaces another member', (graph) => (graph.packages[2].id = graph.packages[1].id)],
    ['duplicate package name', (graph) => (graph.packages[2].name = graph.packages[1].name)],
    ['invalid package name', (graph) => (graph.packages[2].name = '')],
    ['missing dependency list', (graph) => delete graph.packages[2].dependencies],
    ['malformed dependency', (graph) => graph.packages[2].dependencies.push({ name: 'hotsheet-cli' })],
    [
      'dangling regular internal edge',
      (graph) => graph.packages[2].dependencies.push({ name: 'hotsheet-missing', kind: null }),
    ],
  ];
  for (const [reason, change] of changes) {
    const graph = cargoMetadataFixture();
    change(graph);
    cases.push([reason, graph]);
  }
  for (const [reason, graph] of cases) assert.equal(rustConsumersFromMetadata(graph, 'hotsheet-cli'), null, reason);
});

test('HS2-55MWQ9 private Rust body changes name direct tests and all Cargo consumers', ROOT_TEST_OPTIONS, () => {
  const before = readFileSync(join(root, rustPath), 'utf8');
  const after = before.replace('message.contains("Broken pipe")', 'message.contains("broken pipe")');
  assert.equal(rustPrivateBodyOnly(before, after), true);
  const metadata = JSON.parse(execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1'], { cwd: root }));
  const consumers = rustConsumersFromMetadata(metadata, 'hotsheet-cli');
  // HS2-JK8Z75: the server and MCP import the shared workflow libraries.
  assert.deepEqual(consumers, ['hotsheet-cli']);
  const plan = edgePreview({ changes: [rustPath], rustBefore: before, rustAfter: after, rustConsumers: consumers });
  assert.equal(plan.mode, 'candidate');
  assert.equal(plan.requiredGate, 'unchanged: the preview never replaces a selected stage (HS2-DAA8AB)');
  assert.ok(plan.suggestedStages.some((item) => item.command.includes('--test broken_pipe')));
  assert.ok(plan.suggestedStages.some((item) => consumers.every((name) => item.command.includes(`-p ${name}`))));
  assert.equal(
    edgePreview({ changes: [rustPath], rustBefore: before, rustAfter: after, rustConsumers: [] }).mode,
    'broad',
  );
});

test('HS2-DNNM6M resolves the declared workspace and falls back for ambiguous metadata', ROOT_TEST_OPTIONS, () => {
  const cli = { id: 'cli', name: 'hotsheet-cli', dependencies: [] };
  const unrelated = { id: 'leaf', name: 'hotsheet-leaf', dependencies: [] };
  const consumer = {
    id: 'consumer',
    name: 'hotsheet-consumer',
    dependencies: [{ name: cli.name, kind: null }],
  };
  const metadata = {
    workspace_members: [cli.id, unrelated.id, consumer.id],
    packages: [cli, unrelated, consumer],
  };
  assert.deepEqual(rustConsumersFromMetadata(metadata, cli.name), [cli.name, consumer.name]);
  assert.equal(rustConsumersFromMetadata(metadata, 'hotsheet-unknown'), null);

  const ambiguous = [
    { ...metadata, workspace_members: [...metadata.workspace_members, cli.id] },
    { ...metadata, packages: [cli, consumer] },
    { ...metadata, packages: [cli, { ...unrelated, id: cli.id }, consumer] },
    { ...metadata, packages: [cli, { ...unrelated, name: cli.name }, consumer] },
    {
      ...metadata,
      packages: [cli, unrelated, { ...consumer, dependencies: [{ name: 'hotsheet-undeclared', kind: null }] }],
    },
  ];
  for (const graph of ambiguous) assert.equal(rustConsumersFromMetadata(graph, cli.name), null);
});

test('HS2-55MWQ9 public, mixed, missing, and ambiguous Rust changes retain the broad gate', ROOT_TEST_OPTIONS, () => {
  const before = readFileSync(join(root, rustPath), 'utf8');
  const consumers = ['hotsheet-cli', 'hotsheet-mcp', 'hotsheet-server'];
  for (const after of [
    before.replace('pub const BROKEN_PIPE_EXIT_CODE: i32 = 0', 'pub const BROKEN_PIPE_EXIT_CODE: i32 = 1'),
    before.replace('pub fn is_broken_pipe_print_panic', 'pub fn recognizes_broken_pipe_print_panic'),
    before.replace('fn mentions_broken_pipe(message: &str)', 'fn mentions_broken_pipe(message: &String)'),
  ]) {
    assert.equal(rustPrivateBodyOnly(before, after), false);
    assert.equal(
      edgePreview({ changes: [rustPath], rustBefore: before, rustAfter: after, rustConsumers: consumers }).mode,
      'broad',
    );
  }
  assert.equal(edgePreview({ changes: [rustPath], rustConsumers: consumers }).mode, 'broad');
  assert.equal(
    edgePreview({ changes: [rustPath, 'docs/contracts/v1/openapi.yaml'], rustConsumers: consumers }).mode,
    'broad',
  );
  assert.equal(edgePreview({ changes: ['crates/hotsheet-server/src/lib.rs'], rustConsumers: consumers }).mode, 'broad');
  assert.equal(edgePreview({ changes: ['migrator/src/export.mjs'] }).mode, 'broad');
  assert.equal(edgePreview({ changes: ['scripts/check.sh'] }).mode, 'broad');
});

test('HS2-55MWQ9 private web module has public-contract and shipped-parent checks', ROOT_TEST_OPTIONS, () => {
  const candidate = edgePreview({ changes: [webPath], webBoundaryReady: true });
  assert.equal(candidate.mode, 'candidate');
  assert.ok(candidate.suggestedStages.some((item) => item.command.includes('src/trailing-task.test.ts')));
  assert.ok(candidate.suggestedStages.some((item) => item.command.includes('tests/providers.spec.ts')));
  assert.equal(edgePreview({ changes: [webPath], webBoundaryReady: false }).mode, 'broad');
  assert.equal(edgePreview({ changes: ['clients/web/src/trailing-task.ts'], webBoundaryReady: true }).mode, 'broad');
  assert.equal(
    edgePreview({ changes: [webPath, 'clients/web/src/trailing-task.ts'], webBoundaryReady: true }).mode,
    'broad',
  );
});

test('HS2-55MWQ9 representative private, public-contract and cross-package plans retain full affected checks', ROOT_TEST_OPTIONS, () => {
  const required = (path) => plan({ stages: fullStages, changes: [path] });
  const privateWeb = required(webPath);
  assert.ok(privateWeb.stages.some((item) => item.selected && item.command === 'npm run test:unit'));
  const publicWeb = required('clients/web/src/trailing-task.ts');
  assert.ok(publicWeb.stages.some((item) => item.selected && item.command === 'npm run test:unit'));
  const publicContract = required('docs/contracts/v1/openapi.yaml');
  assert.ok(publicContract.stages.some((item) => item.selected && item.command === 'npm run test:unit'));
  const serverRoute = required('crates/hotsheet-server/src/lib.rs');
  for (const group of ['rust', 'web', 'migrator'])
    assert.ok(
      serverRoute.stages.some((item) => item.selected && item.group === group),
      group,
    );
  const exporter = required('migrator/src/export.mjs');
  for (const group of ['rust', 'web', 'migrator'])
    assert.ok(
      exporter.stages.some((item) => item.selected && item.group === group),
      group,
    );
  const unknown = required('scripts/unknown-gate-input.mjs');
  assert.equal(unknown.mode, 'full');
  assert.ok(unknown.stages.every((item) => item.selected));
});

test('HS2-55MWQ9 repository proof requires an existing changed private file and all boundary inputs', ROOT_TEST_OPTIONS, (t) => {
  const repo = mkdtempSync(join(tmpdir(), 'hs2-55mwq9-edge-'));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const put = (path, body) => {
    mkdirSync(dirname(join(repo, path)), { recursive: true });
    writeFileSync(join(repo, path), body);
  };
  const git = (...args) =>
    execFileSync('git', args, { cwd: repo, env: withoutGitRepositoryEnv(process.env), encoding: 'utf8' }).trim();
  git('init', '--quiet', '-b', 'main');
  git('config', 'user.name', 'Synthetic');
  git('config', 'user.email', 'synthetic@invalid.example');
  put(webPath, 'export const delay = 250;\n');
  put('clients/web/src/trailing-task.ts', "import { createTrailingTaskInternal } from './trailing-task-internal';\n");
  put('clients/web/eslint.config.mjs', "'**/trailing-task-internal'\n");
  put('clients/web/src/trailing-task.test.ts', 'HS2-K5E2KF preserves the public delay\n');
  put('clients/web/tests/providers.spec.ts', 'defers ticket refresh without hiding an open metadata popup\n');
  put(
    'clients/web/src/app/runtime.tsx',
    "import { createTrailingTask } from '../trailing-task';\ncreateTrailingTask<TicketView>();\n",
  );
  git('add', '.');
  git('commit', '--quiet', '-m', 'baseline');
  const base = git('rev-parse', 'HEAD');
  assert.equal(edgePreviewForRepo(repo, base, [webPath]).mode, 'broad', 'unchanged file is not an edit');
  put(webPath, 'export const delay = 251;\n');
  assert.equal(edgePreviewForRepo(repo, base, [webPath]).mode, 'candidate');
  put('clients/web/eslint.config.mjs', 'missing boundary\n');
  assert.equal(edgePreviewForRepo(repo, base, [webPath]).mode, 'broad');
  assert.equal(edgePreviewForRepo(repo, null, [webPath]).mode, 'broad');
});
