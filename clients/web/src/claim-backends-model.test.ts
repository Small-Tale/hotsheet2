import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';
import { parse } from 'yaml';
import type * as z from 'zod/v3';

import {
  boundClaimSources,
  CLAIM_BACKEND_KINDS,
  claimBackendChoices,
  claimBackendDraftFromForm,
  claimBackendDraftProblem,
  claimBackendScope,
  claimBackendSummary,
  claimBackendTakesProvisional,
  claimBackendTestSummary,
  claimBackendWriteFromDraft,
  claimSourceTarget,
  emptyClaimBackendDraft,
} from './claim-backends-model';
import {
  claimBackendChangeSchema,
  claimBackendConfigurationSchema,
  type ClaimBackendList,
  claimBackendListSchema,
  claimBackendScopeSchema,
  claimBackendSourceChoiceSchema,
  claimBackendTestReportSchema,
  claimBackendWriteResultSchema,
} from './claim-backends-response-schema';
import { parseClaimBackendList, ServerResponseShapeError } from './server-response-parsers';
import { defined } from './test-defined';

const contract = parse(readFileSync(new URL('../../../docs/contracts/v1/openapi.yaml', import.meta.url), 'utf8')) as {
  components: { schemas: Record<string, { required?: string[]; properties: Record<string, unknown> }> };
};

const LIST: ClaimBackendList = {
  scopes: [
    {
      scope: 'machine',
      configurations: [
        {
          scope: 'machine',
          id: 'box',
          kind: 'local',
          settings: {},
          credential: null,
          offline: 'fail_closed',
          bindings: ['project namespace builds'],
        },
      ],
      namespaces: [],
      sources: [{ source: 'conn-1', configuration: 'box' }],
    },
    {
      scope: 'project',
      configurations: [
        {
          scope: 'project',
          id: 'team',
          kind: 'git_ref',
          settings: { remote: 'origin' },
          credential: 'resource-claims.team',
          offline: 'provisional',
          bindings: [],
        },
      ],
      namespaces: [{ namespace: 'builds', configuration: 'box' }],
      sources: [{ source: 'store:abc', configuration: 'team' }],
    },
  ],
};

const form = (entries: Record<string, string>) => {
  const data = new FormData();
  for (const [key, value] of Object.entries(entries)) data.set(key, value);
  return data;
};

describe('HS2-VXGJTD claim backend wire schemas match the OpenAPI contract', () => {
  it.each([
    { name: 'ClaimBackendConfiguration', schema: claimBackendConfigurationSchema },
    { name: 'ClaimBackendScope', schema: claimBackendScopeSchema },
    { name: 'ClaimBackendSourceChoice', schema: claimBackendSourceChoiceSchema },
    { name: 'ClaimBackendList', schema: claimBackendListSchema },
    { name: 'ClaimBackendTestReport', schema: claimBackendTestReportSchema },
    { name: 'ClaimBackendChange', schema: claimBackendChangeSchema },
    { name: 'ClaimBackendWriteResult', schema: claimBackendWriteResultSchema },
  ] as { name: string; schema: z.AnyZodObject }[])('$name properties and required fields', ({ name, schema }) => {
    const documented = defined(contract.components.schemas[name]);
    const required = Object.entries(schema.shape as Record<string, z.ZodTypeAny>)
      .filter(([, field]) => !field.safeParse(undefined).success)
      .map(([key]) => key);
    expect(Object.keys(schema.shape).sort()).toEqual(Object.keys(documented.properties).sort());
    expect(required.sort()).toEqual([...(documented.required ?? [])].sort());
  });

  it('parses a list and refuses a malformed one at the boundary', () => {
    expect(parseClaimBackendList(LIST)).toEqual(LIST);
    expect(() => parseClaimBackendList({ scopes: [{ scope: 'site' }] })).toThrow(ServerResponseShapeError);
  });
});

describe('HS2-VXGJTD claim backend model', () => {
  it('summarizes a configuration without any key material', () => {
    const [team] = claimBackendScope(LIST, 'project').configurations;
    expect(claimBackendSummary(defined(team))).toBe(
      'Git Ref · remote origin · provisional when offline · key in resource-claims.team · not bound',
    );
    expect(claimBackendSummary(defined(claimBackendScope(LIST, 'machine').configurations[0]))).toBe(
      'Local · bound to namespace builds',
    );
  });

  it('reads a test answer as ready or as what is missing', () => {
    expect(claimBackendTestSummary({ configuration: 'a', kind: 'local', ok: true, reachable: true })).toBe(
      'Ready: reachable.',
    );
    expect(
      claimBackendTestSummary({ configuration: 'a', kind: 'git_ref', ok: true, reachable: true, key_present: true }),
    ).toBe('Ready: reachable, key present.');
    expect(
      claimBackendTestSummary({
        configuration: 'a',
        kind: 'git_ref',
        ok: false,
        reachable: false,
        key_present: false,
        error: 'backend_unreachable: no remote',
        next_steps: ['run generate'],
      }),
    ).toBe('Not reachable. No key on this machine. backend_unreachable: no remote Next: run generate');
  });

  it('offers project bindings both scopes and machine bindings the machine only', () => {
    expect(claimBackendChoices(LIST, 'project')).toEqual(['team', 'box']);
    expect(claimBackendChoices(LIST, 'machine')).toEqual(['box']);
    expect(claimBackendChoices(undefined, 'project')).toEqual([]);
    expect(boundClaimSources(LIST)).toEqual(['store:abc', 'conn-1']);
    expect(claimBackendScope(undefined, 'machine').configurations).toEqual([]);
  });

  it('keeps typed fields across a kind change and drops another kind’s settings on write', () => {
    let draft = claimBackendDraftFromForm(
      form({
        'claim-backend-scope': 'machine',
        'claim-backend-id': ' team ',
        'claim-backend-kind': 'git-ref',
        'claim-backend-key': 'keyed',
      }),
      emptyClaimBackendDraft(),
    );
    draft = claimBackendDraftFromForm(
      form({ 'claim-backend-setting-remote': 'upstream', 'claim-backend-offline': 'provisional' }),
      draft,
    );
    expect(draft).toMatchObject({ scope: 'machine', id: 'team', kind: 'git-ref', credential: true, provisional: true });
    expect(claimBackendWriteFromDraft(draft)).toEqual({
      kind: 'git-ref',
      settings: { remote: 'upstream' },
      credential: true,
      offline: 'provisional',
    });
    // Switching to Local keeps the draft but writes no git-ref settings or offline policy.
    const local = claimBackendDraftFromForm(form({ 'claim-backend-kind': 'local' }), draft);
    expect(claimBackendWriteFromDraft(local)).toEqual({ kind: 'local', settings: {}, credential: true });
    // An unknown kind is ignored rather than trusted.
    expect(claimBackendDraftFromForm(form({ 'claim-backend-kind': 'mystery' }), local).kind).toBe('local');
  });

  it('offers and writes the provisional offline policy only for Git Ref and External Plugin (HS2-NYXQ3Y)', () => {
    expect(CLAIM_BACKEND_KINDS.map((kind) => [kind.value, claimBackendTakesProvisional(kind.value)])).toEqual([
      ['local', false],
      ['git-ref', true],
      ['upstash-redis', false],
      ['external', true],
    ]);
    const external = claimBackendDraftFromForm(
      form({
        'claim-backend-id': 'vault',
        'claim-backend-kind': 'external',
        'claim-backend-setting-plugin': 'vault',
        'claim-backend-offline': 'provisional',
      }),
      emptyClaimBackendDraft(),
    );
    expect(claimBackendWriteFromDraft(external)).toEqual({
      kind: 'external',
      settings: { plugin: 'vault' },
      credential: false,
      offline: 'provisional',
    });
    // Back to Refuse Claims, then to Upstash Redis: neither writes an offline policy.
    const refused = claimBackendDraftFromForm(form({ 'claim-backend-offline': 'fail-closed' }), external);
    expect(claimBackendWriteFromDraft(refused)).not.toHaveProperty('offline');
    const upstash = claimBackendDraftFromForm(
      form({ 'claim-backend-kind': 'upstash-redis', 'claim-backend-offline': 'provisional' }),
      refused,
    );
    expect(upstash.provisional).toBe(true);
    expect(claimBackendWriteFromDraft(upstash)).not.toHaveProperty('offline');
  });

  it('names what blocks each dialog', () => {
    const draft = emptyClaimBackendDraft();
    expect(claimBackendDraftProblem('add', draft)).toContain('An ID is');
    expect(claimBackendDraftProblem('add', { ...draft, id: 'a..b' })).toContain('An ID is');
    expect(claimBackendDraftProblem('add', { ...draft, id: 'redis', kind: 'upstash-redis' })).toBe(
      'Enter the REST URL.',
    );
    expect(claimBackendDraftProblem('add', { ...draft, id: 'box' })).toBeUndefined();
    expect(claimBackendDraftProblem('bind-namespace', { ...draft, namespace: 'Builds' })).toContain('A namespace');
    expect(claimBackendDraftProblem('bind-namespace', { ...draft, namespace: 'builds' })).toBe('Choose a backend.');
    expect(claimBackendDraftProblem('bind-namespace', { ...draft, namespace: 'builds', target: 'backend:box' })).toBe(
      undefined,
    );
    expect(claimBackendDraftProblem('bind-source', draft)).toBe('Choose a source.');
    expect(claimBackendDraftProblem('bind-source', { ...draft, source: 'conn-1' })).toContain('Choose a backend');
    expect(claimBackendDraftProblem('import-key', draft)).toBeUndefined();
  });

  it('turns a source target choice into its request body', () => {
    expect(claimSourceTarget('backend:team')).toEqual({ configuration: 'team' });
    expect(claimSourceTarget('like:store:abc')).toEqual({ like: 'store:abc' });
    expect(claimSourceTarget('backend:')).toBeUndefined();
    expect(claimSourceTarget('')).toBeUndefined();
  });
});
