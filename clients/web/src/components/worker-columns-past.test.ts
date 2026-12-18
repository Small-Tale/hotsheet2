import { describe, expect, it } from 'vitest';

import type { WorkerRow, WorkerView } from '../worker-view-model';
import { WorkerColumns, type WorkerColumnsProps } from './worker-columns';

const live = (id: string): WorkerRow => ({
  id,
  role: 'worker',
  generation: 'g1',
  parent: null,
  label: id,
  tool: 'Codex',
  connection_kind: 'terminal',
  connection_id: id,
  connection_available: true,
  observed_alive: true,
  process_busy: false,
  availability: 'live',
  lease_expires_at: 2_000_000_000,
  tickets: [],
  planned: [],
});
const LAST_SEEN = 1_800_000_000;
const past = (id: string): WorkerRow => ({
  ...live(id),
  tool: null,
  connection_kind: null,
  connection_available: false,
  observed_alive: null,
  process_busy: null,
  availability: 'disconnected',
  lease_expires_at: LAST_SEEN,
});
const view = (workers: WorkerRow[], past_workers?: number, source_id = 'git'): WorkerView => ({
  cursor: 'c',
  project_id: 'p',
  source_id,
  connection_coverage: true,
  uncovered_sources: [],
  workers,
  ...(past_workers === undefined ? {} : { past_workers }),
});
const render = (overrides: Partial<WorkerColumnsProps>) =>
  String(
    WorkerColumns({
      views: [],
      details: {},
      ticketRow: () => ({ slug: '', title: '', status: 'started', priority: 'default', category: 'task', tags: [] }),
      loading: false,
      sourceErrors: [],
      sources: [{ connectionId: 'git', name: 'Git tickets', capabilities: { native_store: true } }],
      layout: 'grid',
      ...overrides,
    }),
  );
const toggle = (markup: string) => /<button[^>]*data-action="toggle-past-workers"[^>]*>/u.exec(markup)?.[0];

describe('HS2-CPBSG9 Workers past-workers toggle', () => {
  it('hides the toggle while the server reports no past workers, or no count at all', () => {
    for (const reported of [undefined, 0]) {
      const markup = render({ views: [view([live('A')], reported)] });
      expect(toggle(markup)).toBeUndefined();
      expect(markup).not.toContain('worker-columns__past');
    }
  });

  it('ends the status strip with an unpressed "N Past" toggle naming the count', () => {
    const markup = render({ views: [view([live('A')], 3)] });
    const button = toggle(markup)!;
    expect(button).toContain('aria-pressed="false"');
    expect(button).toContain('aria-label="Show 3 Past Workers"');
    expect(button).toContain('data-past-workers-toggle="3"');
    expect(markup).toContain('3 Past');
    // The strip holds the toggle as its last item, above the columns.
    const strip = markup.indexOf('worker-columns__status'),
      control = markup.indexOf('worker-columns__past'),
      track = markup.indexOf('data-component="column-track"');
    expect(strip).toBeGreaterThan(-1);
    expect(control).toBeGreaterThan(strip);
    expect(track).toBeGreaterThan(control);
    expect(render({ views: [view([live('A')], 1)] })).toContain('aria-label="Show 1 Past Worker"');
  });

  it('sums the count over shown sources and ignores a source that failed', () => {
    const views = [view([live('A')], 2, 'one'), view([], 1, 'two')];
    expect(toggle(render({ views }))).toContain('data-past-workers-toggle="3"');
    const failed = render({ views, sourceErrors: [{ connectionId: 'two', name: 'Two', message: 'down' }] });
    expect(toggle(failed)).toContain('data-past-workers-toggle="2"');
  });

  it('shows past workers as normal columns with a muted Past badge and last-seen time while pressed', () => {
    const markup = render({ views: [view([live('A'), past('Earlier')], 1)], showPast: true });
    expect(toggle(markup)).toContain('aria-pressed="true"');
    expect(markup).toContain('data-worker-column="A"');
    expect(markup).toContain('data-worker-column="Earlier"');
    expect(markup.match(/data-worker-past="true"/gu)).toHaveLength(1);
    const column = markup.slice(markup.indexOf('data-worker-column="Earlier"'));
    expect(column).toMatch(/data-worker-past=""[^>]*>[\s\S]*?Past/u);
    expect(column).toContain(`Last seen ${new Date(LAST_SEEN * 1000).toLocaleString()}`);
    // One indicator: the Past badge replaces the Disconnected warning, and a live card is untouched.
    expect(column).not.toContain('Disconnected');
    const liveColumn = markup.slice(
      markup.indexOf('data-worker-column="A"'),
      markup.indexOf('data-worker-column="Earlier"'),
    );
    expect(liveColumn).toContain('Available');
    expect(liveColumn).not.toContain('data-worker-last-seen');
  });

  it('leaves out past rows a read still carries once the toggle is off, then brings them back', () => {
    const views = [view([live('A'), past('Earlier')], 1)];
    const off = render({ views, showPast: false });
    expect(off).not.toContain('data-worker-column="Earlier"');
    expect(toggle(off)).toContain('aria-pressed="false"');
    const on = render({ views, showPast: true });
    expect(on).toContain('data-worker-column="Earlier"');
    expect(render({ views, showPast: false })).not.toContain('data-worker-column="Earlier"');
  });

  it('never marks a worker past while another source still has work for it', () => {
    const busy = { ...past('Shared'), planned: [] };
    const other: WorkerRow = {
      ...past('Shared'),
      planned: [
        {
          entry: {
            operation: 'op',
            worker: 'Shared',
            generation: 'g1',
            ticket: { connection_id: 'two', native_id: 'n' },
            slug: 'HS2-N',
          },
          reasons: [],
        },
      ],
    };
    const markup = render({ views: [view([busy], 1, 'one'), view([other], 0, 'two')], showPast: false });
    expect(markup).toContain('data-worker-column="Shared"');
    expect(markup).not.toContain('data-worker-past="true"');
  });

  it('keeps the toggle reachable when only past workers exist, with truthful zero-state copy', () => {
    const hidden = render({ views: [view([], 2)] });
    expect(toggle(hidden)).toContain('aria-pressed="false"');
    expect(hidden).toContain('No current workers for this project.');
    expect(hidden).not.toContain('No workers are registered');
    const shown = render({ views: [view([past('Earlier'), past('Older')], 2)], showPast: true });
    expect(shown).toContain('data-worker-column="Older"');
    expect(shown).not.toContain('No current workers');
  });
});
