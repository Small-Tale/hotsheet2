import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';
import { parse } from 'yaml';

import {
  CHANGE_EVENT_KINDS,
  CHANGE_POLL_DEFAULT_TIMEOUT_MS,
  CHANGE_POLL_MAX_TIMEOUT_MS,
  CHANGE_STREAM_HEARTBEAT_IDLE_MS,
  CHANGE_STREAM_HEARTBEAT_INTERVAL_MS,
  CHANGE_STREAM_HEARTBEAT_TYPE,
  changePollPath,
} from './change-stream-protocol';
import { defined } from './test-defined';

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
    const timeout = defined(openapi.paths['/ws/poll']).get.parameters.find(
      (parameter) => parameter.name === 'timeout_ms',
    );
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

describe('HS2-0WJ4W6 shared SharedWorker heartbeat defaults', () => {
  it('keeps the wire type, page cadence and liveness window', () => {
    expect(CHANGE_STREAM_HEARTBEAT_TYPE).toBe('heartbeat');
    expect(CHANGE_STREAM_HEARTBEAT_INTERVAL_MS).toBe(20_000);
    expect(CHANGE_STREAM_HEARTBEAT_IDLE_MS).toBe(90_000);
    // Several pings fit inside one liveness window, so one late answer never lapses a live peer.
    expect(CHANGE_STREAM_HEARTBEAT_IDLE_MS / CHANGE_STREAM_HEARTBEAT_INTERVAL_MS).toBeGreaterThanOrEqual(4);
  });

  it.each(['change-stream-shared-hub.ts', 'features/project-change-streams.ts'])(
    '%s takes the heartbeat type and defaults from the protocol instead of literals',
    (file) => {
      const source = readFileSync(new URL(file, import.meta.url), 'utf8');
      expect(source).toMatch(/from '\.{1,2}\/change-stream-protocol'/);
      expect(source).not.toMatch(/['"]heartbeat['"]/);
      expect(source).not.toMatch(/\b(?:20|90)_?000\b/);
    },
  );
});
