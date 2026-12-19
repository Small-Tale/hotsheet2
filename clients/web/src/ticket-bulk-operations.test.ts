import { describe, expect, it } from 'vitest';

import type { Capabilities, CheckoutTicketCounts, TicketRow } from './api';
import { defined } from './test-defined';
import {
  bulkTagChoices,
  BulkTicketMutationSequencer,
  bulkTicketPatch,
  canAtomicallyBulkUpdate,
  canBulkUpdate,
  isBulkReopenSelection,
  projectBulkTicketCounts,
  ticketGroupDisabledReason,
  ticketGroupMenuModel,
  ticketUpNextDisabledReason,
} from './ticket-bulk-operations';

const ticket = (slug: string, connection_id = 'git', tags: string[] = []): TicketRow => ({
  connection_id,
  native_id: slug,
  qualified_id: `${connection_id}:${slug}`,
  id: slug,
  slug,
  title: slug,
  up_next: false,
  feedback_needed: false,
  tags,
  blocked_by: [],
  claim_count: 0,
});
const capabilities = (update: boolean, atomic_batch = update) => ({ update, atomic_batch }) as Capabilities;

describe('bulk ticket operations', () => {
  it('keeps unseen Completed totals available through verify then archive projections', () => {
    const counts: CheckoutTicketCounts = {
        total: 309,
        queued: 309,
        backlog: 0,
        archive: 0,
        open: 0,
        up_next: 0,
        active: 0,
        started: 0,
        verified: 0,
        completed_today: 0,
      },
      completed = Array.from({ length: 100 }, (_, index) => ({ ...ticket(`CP${index}`), status: 'completed' })),
      verified = completed.map((item) => ({ ...item, status: 'verified' })),
      archived = verified.map((item) => ({ ...item, status: 'archive' }));
    const afterVerify = projectBulkTicketCounts(
      counts,
      completed.map((before, index) => ({ before, after: defined(verified[index]) })),
    );
    expect(afterVerify).toMatchObject({ queued: 309, archive: 0, verified: 100 });
    expect(afterVerify.queued - afterVerify.open - (afterVerify.verified ?? 0)).toBe(209);
    const afterArchive = projectBulkTicketCounts(
      afterVerify,
      verified.map((before, index) => ({ before, after: defined(archived[index]) })),
    );
    expect(afterArchive).toMatchObject({ queued: 209, archive: 100, verified: 0 });
    expect(afterArchive.queued - afterArchive.open - (afterArchive.verified ?? 0)).toBe(209);
  });
  it('allows best-effort bulk updates while distinguishing atomic providers', () => {
    const selected = [ticket('ONE', 'git'), ticket('TWO', 'jira')];
    expect(canBulkUpdate(selected, (id) => capabilities(id === 'git'))).toBe(false);
    expect(canBulkUpdate(selected, () => capabilities(true))).toBe(true);
    expect(canBulkUpdate(selected, () => capabilities(true, false))).toBe(true);
    expect(canBulkUpdate([], () => capabilities(true))).toBe(false);
    expect(canAtomicallyBulkUpdate(selected, () => capabilities(true))).toBe(true);
    expect(canAtomicallyBulkUpdate(selected, () => capabilities(true, false))).toBe(false);
  });

  it('builds field and soft-delete patches', () => {
    expect(bulkTicketPatch(ticket('ONE'), { kind: 'field', field: 'priority', value: 'high' })).toEqual({
      priority: 'high',
    });
    expect(bulkTicketPatch(ticket('ONE'), { kind: 'reopen' })).toEqual({ status: 'not_started', up_next: true });
    expect(bulkTicketPatch(ticket('ONE'), { kind: 'delete' })).toEqual({ status: 'deleted' });
  });

  it('only admits complete selections of multiple Verified or Archive rows for batch reopen (HS2-BWVD81)', () => {
    const verified = { ...ticket('VERIFIED'), status: 'verified' },
      archived = { ...ticket('ARCHIVED'), status: 'archive' };
    expect(isBulkReopenSelection([verified, archived])).toBe(true);
    expect(isBulkReopenSelection([verified, archived], 3)).toBe(false);
    expect(isBulkReopenSelection([archived])).toBe(false);
    expect(isBulkReopenSelection([verified, ticket('OTHER')])).toBe(false);
    for (const status of ['completed', 'started', 'deleted', 'moved']) {
      expect(isBulkReopenSelection([verified, { ...ticket('OTHER'), status }])).toBe(false);
    }
  });

  it('adds and removes a tag per ticket without duplicates or empty writes', () => {
    const tagged = ticket('ONE', 'git', ['client', 'bug']);
    expect(bulkTicketPatch(tagged, { kind: 'add-tag', tag: ' regression ' })).toEqual({
      tags: ['client', 'bug', 'regression'],
    });
    expect(bulkTicketPatch(tagged, { kind: 'add-tag', tag: 'client' })).toBeUndefined();
    expect(bulkTicketPatch(tagged, { kind: 'remove-tag', tag: 'client' })).toEqual({ tags: ['bug'] });
    expect(bulkTicketPatch(tagged, { kind: 'remove-tag', tag: 'missing' })).toBeUndefined();
    expect(bulkTicketPatch(tagged, { kind: 'add-tag', tag: ' ' })).toBeUndefined();
  });

  it('collects stable unique remove choices across a mixed selection', () => {
    expect(
      bulkTagChoices([ticket('ONE', 'git', ['zeta', 'client']), ticket('TWO', 'git', ['client', 'alpha'])]),
    ).toEqual(['alpha', 'client', 'zeta']);
  });

  it('starts a later same-project mutation after the prior commit exposes fresh tokens', async () => {
    const sequencer = new BulkTicketMutationSequencer();
    const events: string[] = [];
    let token = 'before-verified';
    let releaseVerified!: () => void;
    const verifiedResponse = new Promise<void>((resolve) => {
      releaseVerified = resolve;
    });
    const verified = sequencer.enqueue('demo', async () => {
      events.push(`verified:${token}`);
      await verifiedResponse;
      token = 'after-verified';
      events.push('verified:committed');
    });
    expect(events).toEqual(['verified:before-verified']);
    const archived = sequencer.enqueue('demo', async () => {
      events.push(`archive:${token}`);
    });

    await Promise.resolve();
    expect(events).toEqual(['verified:before-verified']);
    releaseVerified();
    await Promise.all([verified, archived]);
    expect(events).toEqual(['verified:before-verified', 'verified:committed', 'archive:after-verified']);
  });

  it('continues the queue after a genuine conflict rolls the prior action back', async () => {
    const sequencer = new BulkTicketMutationSequencer();
    const events: string[] = [];
    const conflict = sequencer.enqueue('demo', async () => {
      events.push('verified:conflict');
      throw new Error('modified concurrently');
    });
    const archive = sequencer.enqueue('demo', async () => {
      events.push('archive:attempted');
      return true;
    });

    await expect(conflict).rejects.toThrow('modified concurrently');
    await expect(archive).resolves.toBe(true);
    expect(events).toEqual(['verified:conflict', 'archive:attempted']);
  });

  // HS2-55RC78: a bulk write waits for queued single-ticket writes of the tickets it touches, so it
  // reads their committed tokens; with nothing queued for those keys it does not wait at all.
  it('reports pending work for the given keys only, and settles once it finishes', async () => {
    const sequencer = new BulkTicketMutationSequencer();
    expect(sequencer.pending(['git:A'])).toBeUndefined();
    let releaseStatus!: () => void;
    const statusResponse = new Promise<void>((resolve) => {
      releaseStatus = resolve;
    });
    const events: string[] = [];
    const status = sequencer.enqueue('git:A', async () => {
      await statusResponse;
      events.push('status:committed');
    });
    expect(sequencer.pending(['git:B'])).toBeUndefined();
    const waited = sequencer.pending(['git:B', 'git:A']);
    expect(waited).toBeInstanceOf(Promise);
    const group = waited!.then(() => events.push('group:reads-tokens'));
    await Promise.resolve();
    expect(events).toEqual([]);
    releaseStatus();
    await Promise.all([status, group]);
    expect(events).toEqual(['status:committed', 'group:reads-tokens']);
    // A failed write still releases its waiters.
    const failed = sequencer.enqueue('git:A', () => Promise.reject(new Error('conflict')));
    const afterFailure = sequencer.pending(['git:A']);
    await expect(failed).rejects.toThrow('conflict');
    await expect(afterFailure).resolves.toBeUndefined();
    await Promise.resolve();
    expect(sequencer.pending(['git:A'])).toBeUndefined();
  });

  it('does not unnecessarily serialize independent projects', async () => {
    const sequencer = new BulkTicketMutationSequencer();
    let releaseDemo!: () => void;
    const demoResponse = new Promise<void>((resolve) => {
      releaseDemo = resolve;
    });
    const demo = sequencer.enqueue('demo', () => demoResponse);
    await expect(sequencer.enqueue('other', async () => 'ready')).resolves.toBe('ready');
    releaseDemo();
    await demo;
  });

  it('builds group patches that skip unchanged tickets and can carry a column status (HS2-PRXD39)', () => {
    const ungrouped = { ...ticket('HS2-U'), status: 'not_started' },
      grouped = { ...ticket('HS2-G'), status: 'started', group: 'Board' };
    expect(bulkTicketPatch(ungrouped, { kind: 'group', group: 'Board' })).toEqual({ group: 'Board' });
    // The same group in another casing is no change; its stored spelling is shared.
    expect(bulkTicketPatch(grouped, { kind: 'group', group: ' board ' })).toBeUndefined();
    expect(bulkTicketPatch(grouped, { kind: 'group', group: 'Search' })).toEqual({ group: 'Search' });
    expect(bulkTicketPatch(grouped, { kind: 'group', group: null })).toEqual({ group: null });
    expect(bulkTicketPatch(ungrouped, { kind: 'group', group: null })).toBeUndefined();
    expect(bulkTicketPatch({ ...ungrouped, group: null }, { kind: 'group', group: null })).toBeUndefined();
    expect(bulkTicketPatch(ungrouped, { kind: 'group', group: 'Board', status: 'started' })).toEqual({
      group: 'Board',
      status: 'started',
    });
    expect(bulkTicketPatch(grouped, { kind: 'group', group: 'Board', status: 'completed' })).toEqual({
      status: 'completed',
    });
    expect(bulkTicketPatch(grouped, { kind: 'group', group: 'Board', status: 'started' })).toBeUndefined();
    // HS2-9KZSD4: an id group is no change only for the same id.
    const sprint = { ...ungrouped, group: '7K3M9P2QXA' };
    expect(bulkTicketPatch(sprint, { kind: 'group', group: '7K3M9P2QXA' })).toBeUndefined();
    expect(bulkTicketPatch(sprint, { kind: 'group', group: '8B4N0R3SYB' })).toEqual({ group: '8B4N0R3SYB' });
  });

  it('offers grouping only when every target provider supports groups (HS2-TX17CM)', () => {
    const git = { update: true, groups: true } as Capabilities,
      github = { update: true } as Capabilities,
      readOnly = { update: false, groups: true } as Capabilities,
      lookup = (id: string) => ({ git, github, readOnly })[id];
    const a = { ...ticket('HS2-A'), group: 'Board' },
      b = { ...ticket('HS2-B'), group: 'board' },
      c = ticket('HS2-C'),
      external = ticket('GH-1', 'github');
    expect(ticketGroupDisabledReason([a, c], lookup)).toBeUndefined();
    expect(ticketGroupDisabledReason([a, external], lookup)).toBe(
      'One or more selected ticket providers do not support groups.',
    );
    expect(ticketGroupDisabledReason([ticket('X', 'readOnly')], lookup)).toBe(
      'One or more selected ticket providers do not support updates.',
    );
    const option = (id: string, name = id, duplicate = false) => ({ id, name, duplicate });
    expect(ticketGroupMenuModel([], [option('Board')], lookup)).toBeUndefined();
    expect(ticketGroupMenuModel([a, b], [option('Board'), option('Search')], lookup)).toEqual({
      groups: [
        { id: 'Board', label: 'Board' },
        { id: 'Search', label: 'Search' },
      ],
      current: 'Board',
      removable: true,
      disabledReason: undefined,
    });
    expect(ticketGroupMenuModel([a, c], [option('Board')], lookup)).toMatchObject({
      current: undefined,
      removable: true,
    });
    expect(ticketGroupMenuModel([c], [], lookup)).toMatchObject({ groups: [], removable: false });
    // HS2-9KZSD4: ids key exactly, and duplicate names show their ids.
    const sprintA = { ...ticket('HS2-D'), group: '7K3M9P2QXA' },
      sprintB = { ...ticket('HS2-E'), group: '8B4N0R3SYB' },
      twins = [option('7K3M9P2QXA', 'Sprint', true), option('8B4N0R3SYB', 'Sprint', true)];
    expect(ticketGroupMenuModel([sprintA], twins, lookup)).toMatchObject({
      groups: [
        { id: '7K3M9P2QXA', label: 'Sprint (7K3M9P2QXA)' },
        { id: '8B4N0R3SYB', label: 'Sprint (8B4N0R3SYB)' },
      ],
      current: '7K3M9P2QXA',
    });
    expect(ticketGroupMenuModel([sprintA, sprintB], twins, lookup)).toMatchObject({ current: undefined });
    expect(ticketGroupMenuModel([c, external], [], lookup)?.disabledReason).toContain('groups');
  });

  it('disables Up Next from the descriptor capability, never the provider name (HS2-Y32T8A)', () => {
    const caps = {
        git: { update: true, up_next: true },
        gitlab: { update: true, up_next: false },
        jira: { update: true, up_next: false },
        readOnly: { update: false, up_next: true },
      } as unknown as Record<string, Capabilities>,
      lookup = (id: string) => caps[id],
      names = (id: string) => ({ gitlab: 'GitLab issues', jira: 'Jira PROJ' })[id];
    expect(ticketUpNextDisabledReason([], lookup, names)).toBeUndefined();
    expect(ticketUpNextDisabledReason([ticket('A'), ticket('B')], lookup, names)).toBeUndefined();
    // Not-yet-loaded capabilities are not known to refuse; the server still refuses a real gap.
    expect(ticketUpNextDisabledReason([ticket('A', 'unknown')], lookup, names)).toBeUndefined();
    expect(ticketUpNextDisabledReason([ticket('G', 'gitlab')], lookup, names)).toBe(
      'GitLab issues tickets do not support Up Next.',
    );
    expect(ticketUpNextDisabledReason([ticket('G', 'gitlab'), ticket('H', 'gitlab')], lookup, names)).toBe(
      'GitLab issues tickets do not support Up Next.',
    );
    expect(ticketUpNextDisabledReason([ticket('G', 'gitlab')], lookup)).toBe(
      "This ticket's provider does not support Up Next.",
    );
    expect(ticketUpNextDisabledReason([ticket('A'), ticket('G', 'gitlab')], lookup, names)).toBe(
      'One or more selected ticket providers do not support Up Next.',
    );
    expect(ticketUpNextDisabledReason([ticket('G', 'gitlab'), ticket('J', 'jira')], lookup, names)).toBe(
      'One or more selected ticket providers do not support Up Next.',
    );
    expect(ticketUpNextDisabledReason([ticket('R', 'readOnly')], lookup, names)).toBe('This ticket cannot be edited.');
    expect(ticketUpNextDisabledReason([ticket('A'), ticket('R', 'readOnly')], lookup, names)).toBe(
      'One or more selected ticket providers do not support updates.',
    );
    // A provider that gains Up Next (HS2-13R2AS) enables it with no client change.
    caps.gitlab = { update: true, up_next: true } as unknown as Capabilities;
    expect(ticketUpNextDisabledReason([ticket('G', 'gitlab')], lookup, names)).toBeUndefined();
  });
});
