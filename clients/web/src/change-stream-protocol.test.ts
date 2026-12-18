import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';
import { parse } from 'yaml';

import {
  CHANGE_EVENT_KINDS,
  CHANGE_POLL_DEFAULT_TIMEOUT_MS,
  CHANGE_POLL_MAX_TIMEOUT_MS,
  changePollPath,
} from './change-stream-protocol';

const contracts = new URL('../../../docs/contracts/v1/', import.meta.url);
const schema = JSON.parse(readFileSync(new URL('change-event.schema.json', contracts), 'utf8')) as {
  properties: { kind: { anyOf: unknown[] } };
  $defs: { known_kind: { enum: string[] } };
};
const openapi = parse(readFileSync(new URL('openapi.yaml', contracts), 'utf8')) as {
  paths: Record<string, { get: { parameters: { name: string; schema: { default?: number; maximum?: number } }[] } }>;
};

describe('HS2-BMG3CP change-stream contract', () => {
  it('names exactly the schema known kinds, sorted, and keeps kind open to newer kinds', () => {
    expect([...CHANGE_EVENT_KINDS]).toEqual(schema.$defs.known_kind.enum);
    expect([...CHANGE_EVENT_KINDS]).toEqual([...CHANGE_EVENT_KINDS].sort());
    expect(new Set(CHANGE_EVENT_KINDS).size).toBe(CHANGE_EVENT_KINDS.length);
    expect(schema.properties.kind.anyOf).toEqual([{ $ref: '#/$defs/known_kind' }, { type: 'string' }]);
  });

  it('uses the OpenAPI /ws/poll default and ceiling', () => {
    const timeout = openapi.paths['/ws/poll'].get.parameters.find((parameter) => parameter.name === 'timeout_ms');
    expect(timeout?.schema.default).toBe(CHANGE_POLL_DEFAULT_TIMEOUT_MS);
    expect(timeout?.schema.maximum).toBe(CHANGE_POLL_MAX_TIMEOUT_MS);
  });

  it('builds the poll path with an optional cursor and encoded client', () => {
    expect(changePollPath('tab 1', undefined, CHANGE_POLL_DEFAULT_TIMEOUT_MS)).toBe(
      '/ws/poll?timeout_ms=25000&client=tab%201',
    );
    expect(changePollPath('tab', 0, 0)).toBe('/ws/poll?timeout_ms=0&since=0&client=tab');
  });
});
