import { readFile } from 'node:fs/promises';
import { join } from 'node:path';

import { expect, it } from 'vitest';

import { realTicketServer } from '../tests/real-ticket-server';

it('HS2-JT2GG9 reports unknown orchestration policy fields through the native server', async () => {
  const fixture = await realTicketServer({ features: 'defaults', canonicalRoot: true });
  const base = `/checkouts/${fixture.checkoutId}/orchestration/policy`;
  const policyFile = join(fixture.root, '.hotsheet2', 'orchestration-policy.json');
  const limits = { machine: { max_sessions: 2 } };
  const actor = { role: 'human', id: 'synthetic-maintainer' };
  try {
    const saved = await fixture.request(base, 'PUT', { expected_revision: null, policy: limits, actor });
    expect(saved).toMatchObject({ revision: expect.any(String), policy: limits });
    const savedBytes = await readFile(policyFile);
    const set = (policy) => ({ expected_revision: saved.revision, policy, actor });
    const unknownFieldError = (path) => `invalid orchestration request: \`${path}\` is not a known field`;
    const extra = { ...limits, schema_version: 1 };

    const cases = [
      ['POST', '/validate', { policy: extra }, unknownFieldError('policy.schema_version')],
      ['POST', '/dry-run', { policy: extra }, unknownFieldError('policy.schema_version')],
      ['PUT', '', set(extra), unknownFieldError('policy.schema_version')],
      [
        'POST',
        '/validate',
        { policy: { machine: { max_sessions: 2, max_sesions: 3 } } },
        unknownFieldError('policy.machine.max_sesions'),
      ],
      ['POST', '/validate', { policy: limits, dry: true }, unknownFieldError('dry')],
      [
        'POST',
        '/validate',
        { policy: { ...limits, [`test field\n${'x'.repeat(160)}`]: 1 } },
        unknownFieldError('policy.testfield'.padEnd(120, 'x')),
      ],
      [
        'POST',
        '/validate',
        { policy: { machine: { max_sessions: 'synthetic-value' } } },
        'invalid orchestration request: invalid target request',
      ],
    ];
    for (const [method, suffix, body, error] of cases) {
      // The success-only fixture helper throws before exposing a refused response.
      const response = await fetch(`${fixture.url}${base}${suffix}`, {
        method,
        headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': fixture.secret },
        body: JSON.stringify(body),
        signal: AbortSignal.timeout(3000),
      });
      expect(response.status, `${method} policy${suffix}`).toBe(400);
      expect(await response.json()).toEqual({ code: 'invalid_request', error });
    }

    expect(await fixture.request(`${base}/validate`, 'POST', { policy: limits })).toMatchObject({ valid: true });
    expect(await fixture.request(base)).toEqual(saved);
    expect(await readFile(policyFile)).toEqual(savedBytes);
  } finally {
    await fixture.stop();
  }
}, 30_000);
