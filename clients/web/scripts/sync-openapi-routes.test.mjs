import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';
import YAML from 'yaml';

import { routeCoverageErrors } from './check-openapi-routes.mjs';
import {
  contractPathCount,
  contractPrettierOptions,
  contractSyncErrors,
  readmeRouteCount,
  routeMethods,
  syncContract,
} from './sync-openapi-routes.mjs';

describe('HS2-ZVB932 contract:sync reproduces the committed contract', () => {
  const long = 'A long description that runs well past the configured print width so that Prettier has to wrap it';
  const wrapped = `openapi: 3.1.0\npaths:\n  /a:\n    get:\n      operationId: a\n      description: ${long} somewhere\n        sensible, regardless of where the author broke the line.\n      responses:\n        '200':\n          description: >-\n            Folded block text stays folded.\n`;

  it('wraps only through Prettier, so any hand wrapping converges to one fixpoint', async () => {
    const options = await contractPrettierOptions();
    const once = await syncContract('.route("/a", get(a))', wrapped, options);
    const rewrapped = wrapped.replace(' somewhere\n        sensible,', ' somewhere sensible,');
    expect(once).toContain('description: >-');
    expect(once).not.toBe(wrapped);
    expect(await syncContract('.route("/a", get(a))', once, options)).toBe(once);
    expect(await syncContract('.route("/a", get(a))', rewrapped, options)).toBe(once);
  });

  it('adds route-only stubs with path parameters and keeps existing operations', async () => {
    const options = await contractPrettierOptions();
    const next = await syncContract(
      '.route("/a", get(a).post(b))\n.route("/tickets/{id}", delete(remove_ticket))',
      wrapped,
      options,
    );
    expect(next).toContain('operationId: a\n');
    expect(next).toMatch(/post:\n {6}operationId: b\n {6}x-hotsheet-contract-depth: route-only/);
    expect(next).toMatch(/\/tickets\/\{id\}:\n {4}parameters:\n {6}- name: id\n {8}in: path/);
    expect(contractPathCount(next)).toBe(2);
    expect(await syncContract('.route("/a", get(a))', next, options)).toBe(next);
  });

  it('reads the README route count across a line break', () => {
    expect(readmeRouteCount('inventories all 12\ncurrent server router paths')).toBe(12);
    expect(readmeRouteCount('no count here')).toBeNull();
  });

  it('reports a stale contract and a stale README count', async () => {
    const source = '.route("/a", get(a))';
    const canonical = await syncContract(source, wrapped, await contractPrettierOptions());
    const readme = (count) => `inventories all ${count} current server router paths`;
    expect(await contractSyncErrors(source, canonical, readme(1))).toEqual([]);
    expect(await contractSyncErrors(source, wrapped, readme(2))).toEqual([
      'docs/contracts/v1/openapi.yaml differs from `npm run contract:sync` output; run it from clients/web',
      'docs/contracts/README.md states 2 router paths; the contract has 1',
    ]);
  });

  // Prettier on the full contract is slow inside Vitest's module runner, so check the real files in plain Node.
  it('leaves the committed contract and README count unchanged', () => {
    const script = fileURLToPath(new URL('./sync-openapi-routes.mjs', import.meta.url));
    const result = spawnSync(process.execPath, [script, '--check'], { encoding: 'utf8' });
    expect(result.stderr).toBe('');
    expect(result.status).toBe(0);
  }, 60_000);
});

describe('OpenAPI route inventory', () => {
  it('reads nested Axum method chains and namespaced handlers', () => {
    const source = `
      .route("/tickets/{id}", get(read_ticket).patch(update_ticket))
      .route(
        "/tickets/{id}/media",
        axum::routing::put(write_media)
          .layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
      )
      .route("/queued", post(provider_write_behind::queue_updates))
    `;
    expect([...routeMethods(source)]).toEqual([
      ['/tickets/{id}', { get: 'read_ticket', patch: 'update_ticket' }],
      ['/tickets/{id}/media', { put: 'write_media' }],
      ['/queued', { post: 'queue_updates' }],
    ]);
  });
});

describe('HS2-140YMZ early route/OpenAPI completeness', () => {
  const source = '.route("/tickets/{id}", get(read_ticket).patch(update_ticket))';
  const operation = { operationId: 'read_ticket', responses: { 200: { description: 'OK' } } };

  it('fails when a newly added route or method has no OpenAPI operation', () => {
    expect(routeCoverageErrors(source, { paths: {} })).toEqual(['Undocumented route: /tickets/{id}']);
    expect(routeCoverageErrors(source, { paths: { '/tickets/{id}': { get: operation } } })).toEqual([
      'Undocumented method: PATCH /tickets/{id}',
    ]);
  });

  it('requires concrete operations and rejects stale paths', () => {
    expect(
      routeCoverageErrors(source, {
        paths: {
          '/tickets/{id}': { get: operation, patch: { ...operation, 'x-hotsheet-contract-depth': 'route-only' } },
          '/removed': { get: operation },
        },
      }),
    ).toEqual(['Incomplete OpenAPI operation: PATCH /tickets/{id}', 'OpenAPI path has no server route: /removed']);
    expect(routeCoverageErrors(source, { paths: { '/tickets/{id}': { get: operation, patch: operation } } })).toEqual(
      [],
    );
  });
});

describe('HS2-0BT74F protected, WebSocket and claim-token contracts', () => {
  const contractFile = new URL('../../../docs/contracts/v1/openapi.yaml', import.meta.url);
  const contract = YAML.parse(readFileSync(contractFile, 'utf8'));
  const otherCredentials = [{ ClientCertificate: [] }, { RemoteSessionCookie: [] }, { RemoteSessionBearer: [] }];
  const attach = contract.paths['/terminals/{id}/attach'].get;
  const resourceToken = contract.paths['/resource-claim-token/{action}'].post;

  it('HS2-DETC2H keeps the native and OpenAPI change-poll ceilings aligned', () => {
    // HS2-9Z828M: HS2-BMG3CP moved the native ceiling into change_contract.rs; the route clamps with it.
    const server = new URL('../../../crates/hotsheet-server/src/', import.meta.url);
    const contractSource = readFileSync(new URL('change_contract.rs', server), 'utf8');
    const nativeMaximum = /^pub\(crate\) const POLL_MAX_TIMEOUT_MS: u64 = ([\d_]+);$/m.exec(contractSource)?.[1];
    // HS2-S17XGB: the web client no longer polls `/ws/poll`; the server route keeps its ceiling until
    // HS2-WFNQKA removes it, so the native constant and the OpenAPI maximum still agree.
    const ceiling = Number(nativeMaximum?.replaceAll('_', ''));
    expect(ceiling).toBe(55_000);
    expect(readFileSync(new URL('routes/store_scoped.rs', server), 'utf8')).toContain(
      '.min(crate::change_contract::POLL_MAX_TIMEOUT_MS)',
    );
    expect(contract.paths['/ws/poll'].get.parameters.find(({ name }) => name === 'timeout_ms')?.schema.maximum).toBe(
      ceiling,
    );
  });

  it('distinguishes protected and WebSocket credential alternatives from the resource token', () => {
    expect(contract.security).toEqual([{ HotsheetSecret: [] }, ...otherCredentials]);
    expect(contract.components.securitySchemes.ClientCertificate).toMatchObject({ type: 'mutualTLS' });
    expect(contract.components.securitySchemes.RemoteSessionBearer).toMatchObject({ type: 'http', scheme: 'bearer' });
    for (const ws of [contract.paths['/ws/sync'].get, attach]) {
      expect(ws.security).toEqual([{ HotsheetQuerySecret: [] }, ...otherCredentials]);
      const secret = ws.parameters.find(({ name }) => name === 'secret');
      expect(secret?.in).toBe('query');
      expect(secret?.required).not.toBe(true);
    }
    expect(resourceToken.security).toEqual([{ ResourceClaimRenewalToken: [] }]);
  });

  it('HS2-X4F64S keeps both telemetry report operations on the local host bearer', () => {
    expect([
      contract.paths['/host-health/provider-usage/api-throughput'].post.security,
      contract.paths['/terminals/{id}/provider-usage'].post.security,
    ]).toEqual([[{ HotsheetSecret: [] }], [{ HotsheetSecret: [] }]]);
  });

  it('describes the attach negotiation and its framed replay and control messages', () => {
    expect(attach.parameters.map(({ name }) => name)).toEqual([
      'secret',
      'replay_protocol',
      'replay_max_bytes',
      'replay_encoding',
      'resume_from',
      'replay_tail_bytes',
    ]);
    for (const control of [
      'terminal_frame',
      'terminal_replay',
      'terminal_liveness',
      'terminal_ping',
      'terminal_pong',
      'resize',
      'pty_size',
    ]) {
      expect(attach.description).toContain(control);
    }
  });

  it('documents the resource-token retry header and rate-limit envelope', () => {
    const rateLimit = resourceToken.responses['429'];
    expect(rateLimit?.headers['Retry-After'].schema).toEqual({ type: 'integer', minimum: 1 });
    expect(rateLimit?.content['application/json'].schema).toMatchObject({
      type: 'object',
      required: ['error', 'code', 'retry_after_seconds'],
      properties: {
        error: { type: 'string' },
        code: { const: 'rate_limited' },
        retry_after_seconds: { type: 'integer', minimum: 1 },
      },
    });
  });
});

describe('HS2-GT2Y5G documents GET reads that reconcile state', () => {
  const contractFile = new URL('../../../docs/contracts/v1/openapi.yaml', import.meta.url);
  const contract = YAML.parse(readFileSync(contractFile, 'utf8'));

  it.each([
    ['/live-state', ['refreshes every hosted store', 'persists', 'live_state']],
    ['/stores/{store_id}/live-state', ['refreshes one hosted store', 'persists', 'live_state']],
    ['/live-history', ['refreshes live snapshots', 'history observations', 'live_state']],
    ['/permissions/rules', ['registers checkout permission vaults', 'permission_rules_changed', 'source=orchestrator']],
    ['/checkouts/{reference}/guidance/rulesync-updates', ['review ticket', 'records the review', 'outdated']],
    [
      '/checkouts/{checkout}/providers/{connection_id}/tickets/{id}/advisory-claim',
      ['at most 16', 'Jira', 'replay ledger', 'change event'],
    ],
  ])('describes the reconciliation performed by GET %s', (path, terms) => {
    const description = String(contract.paths[path]?.get?.description ?? '').replace(/\s+/g, ' ');
    for (const term of terms) expect(description).toContain(term);
  });

  it('states when clients should bypass caches and how they should retry', () => {
    const readme = readFileSync(new URL('../../../docs/contracts/README.md', import.meta.url), 'utf8');
    const guidance = readme.split('## GET reads that reconcile state\n')[1]?.split('\n## ')[0] ?? '';
    for (const term of ['authenticated', 'bypass', 'prefetch', 'retry', 'bounded backoff', 'change stream'])
      expect(guidance).toContain(term);
  });
});
