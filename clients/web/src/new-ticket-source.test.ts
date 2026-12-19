import { describe, expect, it } from 'vitest';

import { type Capabilities, type ProviderDescriptor } from './api';
import {
  isNativeStoreSource,
  newTicketCreationSourceId,
  newTicketUpNextDisabledReason,
  projectTicketSources,
  rememberNewTicketSource,
  resolveNewTicketSource,
  writableTicketSources,
  writeBehindConnectionIds,
} from './new-ticket-source';

const capabilities = (create: boolean) => ({ create, attachments: create }) as Capabilities;
const descriptor = (connection_id: string, create: boolean, isDefault = false): ProviderDescriptor => ({
  connection_id,
  provider: connection_id.startsWith('git') ? 'git' : 'github',
  display_name: `${connection_id} tickets`,
  locator: `/${connection_id}`,
  default: isDefault,
  capabilities: capabilities(create),
});

describe('new ticket source selection (HS2-NZMJBJ)', () => {
  it('projects the default source and every addressable source', () => {
    expect(projectTicketSources([])).toBeUndefined();
    const sources = projectTicketSources([descriptor('git-a', true), descriptor('github-b', true, true)])!;
    expect(sources.name).toBe('github-b tickets');
    expect(sources.connectionId).toBe('github-b');
    expect(sources.sources.map((item) => [item.connectionId, item.default])).toEqual([
      ['git-a', false],
      ['github-b', true],
    ]);
    // Without an explicit default the first descriptor is the default, as before.
    expect(projectTicketSources([descriptor('git-a', true), descriptor('github-b', true)])!.connectionId).toBe('git-a');
  });

  it('offers only sources that can create tickets', () => {
    const sources = projectTicketSources([
      descriptor('git-a', true, true),
      descriptor('jira-ro', false),
      descriptor('github-b', true),
    ]);
    expect(writableTicketSources(sources).map((item) => item.connectionId)).toEqual(['git-a', 'github-b']);
    expect(writableTicketSources(undefined)).toEqual([]);
  });

  it('keeps an unreviewed legacy source visible but unavailable for creation', () => {
    const sources = projectTicketSources([
      { ...descriptor('git-a', true, true), identity_review_required: true },
      descriptor('github-b', true),
    ]);
    expect(sources?.sources[0]).toMatchObject({ identityReviewRequired: true, capabilities: { create: false } });
    expect(writableTicketSources(sources)).toEqual([]);
    expect(resolveNewTicketSource(sources)?.capabilities.create).toBe(false);
  });

  it('keeps a mismatched Git source visible for repair but blocks creation across its checkout', () => {
    const sources = projectTicketSources([
      { ...descriptor('git-a', true, true), identity_mismatch: true },
      descriptor('github-b', true),
    ]);
    expect(sources?.sources[0]).toMatchObject({ identityMismatch: true, capabilities: { create: false } });
    expect(writableTicketSources(sources)).toEqual([]);
  });

  it('keeps an unavailable Git source visible for repair but blocks creation', () => {
    const sources = projectTicketSources([{ ...descriptor('git-a', true, true), store_unavailable: true }]);
    expect(sources?.sources[0]).toMatchObject({ storeUnavailable: true, capabilities: { create: false } });
    expect(writableTicketSources(sources)).toEqual([]);
  });

  it('prefers the last-used writable source, then the default, then the first writable one', () => {
    const sources = projectTicketSources([
      descriptor('git-a', true, true),
      descriptor('jira-ro', false),
      descriptor('github-b', true),
    ]);
    expect(resolveNewTicketSource(sources)?.connectionId).toBe('git-a');
    expect(resolveNewTicketSource(sources, 'github-b')?.connectionId).toBe('github-b');
    // A remembered source that was removed or became read-only falls back to the default.
    expect(resolveNewTicketSource(sources, 'gone')?.connectionId).toBe('git-a');
    expect(resolveNewTicketSource(sources, 'jira-ro')?.connectionId).toBe('git-a');
    const readOnlyDefault = projectTicketSources([descriptor('jira-ro', false, true), descriptor('github-b', true)]);
    expect(resolveNewTicketSource(readOnlyDefault)?.connectionId).toBe('github-b');
    // With nothing writable the default still answers, so callers see create: false.
    const readOnly = projectTicketSources([descriptor('jira-ro', false, true)]);
    expect(resolveNewTicketSource(readOnly)).toMatchObject({
      connectionId: 'jira-ro',
      capabilities: { create: false },
    });
    expect(resolveNewTicketSource(undefined)).toBeUndefined();
  });

  it('remembers the last-used source per project without touching other projects', () => {
    let remembered: Record<string, string> = {};
    remembered = rememberNewTicketSource(remembered, 'p1', 'github-b');
    remembered = rememberNewTicketSource(remembered, 'p2', 'git-a');
    const before = remembered;
    remembered = rememberNewTicketSource(remembered, 'p1', 'git-a');
    expect(remembered).toEqual({ p1: 'git-a', p2: 'git-a' });
    expect(before).toEqual({ p1: 'github-b', p2: 'git-a' });
  });

  it('routes a sole writable non-default source explicitly', () => {
    const defaultWritable = projectTicketSources([descriptor('git-a', true, true)]);
    expect(newTicketCreationSourceId(defaultWritable, resolveNewTicketSource(defaultWritable))).toBeUndefined();
    const alternate = projectTicketSources([descriptor('jira-ro', false, true), descriptor('github-b', true)]);
    expect(newTicketCreationSourceId(alternate, resolveNewTicketSource(alternate))).toBe('github-b');
    const twoWritable = projectTicketSources([descriptor('git-a', true, true), descriptor('github-b', true)]);
    expect(newTicketCreationSourceId(twoWritable, resolveNewTicketSource(twoWritable))).toBe('git-a');
    expect(newTicketCreationSourceId(twoWritable, resolveNewTicketSource(twoWritable, 'github-b'))).toBe('github-b');
  });

  it('disables a new ticket Up Next only for a source whose capability refuses it (HS2-Y32T8A)', () => {
    const source = (up_next: boolean | undefined) => ({
      name: 'Jira PROJ',
      capabilities: { create: true, up_next } as unknown as Capabilities,
    });
    expect(newTicketUpNextDisabledReason(undefined)).toBeUndefined();
    expect(newTicketUpNextDisabledReason(source(true))).toBeUndefined();
    expect(newTicketUpNextDisabledReason(source(undefined))).toBeUndefined();
    expect(newTicketUpNextDisabledReason(source(false))).toBe('Jira PROJ tickets do not support Up Next.');
  });
});

describe('HS2-Y8GQEW provider behavior from descriptor capabilities', () => {
  const source = (connection_id: string, provider: string, flags: Partial<Capabilities>): ProviderDescriptor => ({
    ...descriptor(connection_id, true),
    provider,
    capabilities: { ...capabilities(true), ...flags },
  });

  it('treats only a source reporting native_store as the native store, whatever its provider id says', () => {
    const project = projectTicketSources([
      source('store', 'git', { native_store: true }),
      source('renamed-store', 'hotsheet-git', { native_store: true }),
      source('plugin', 'git', { native_store: false }),
      source('older-server-store', 'git', {}),
      source('older-server-jira', 'jira', {}),
    ])!;
    // A server before HS2-ADTBCY omits the flag; only then does the `git` id stand in for it.
    expect(project.sources.map(isNativeStoreSource)).toEqual([true, true, false, true, false]);
    expect(isNativeStoreSource(undefined)).toBe(false);
    expect(isNativeStoreSource({})).toBe(false);
  });

  it('keeps native_store when a checkout review withholds create', () => {
    const project = projectTicketSources([
      { ...source('store', 'git', { native_store: true }), identity_review_required: true },
    ])!;
    expect(project.sources[0]?.capabilities.create).toBe(false);
    expect(isNativeStoreSource(project.sources[0])).toBe(true);
  });

  it('refreshes the outbox for every write-behind source, not a named provider', () => {
    const project = projectTicketSources([
      source('store', 'git', { native_store: true }),
      source('jira-eng', 'jira', { write_behind: true }),
      source('jira-off', 'jira', { write_behind: false }),
      source('plugin-queue', 'linear', { write_behind: true }),
    ])!;
    expect(writeBehindConnectionIds(project.sources)).toEqual(['jira-eng', 'plugin-queue']);
    expect(writeBehindConnectionIds(undefined)).toEqual([]);
  });
});
