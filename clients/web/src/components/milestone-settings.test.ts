import { describe, expect, it } from 'vitest';

import type { MilestoneSummary } from '../api';
import { workFocusView } from '../features/milestone-work-focus';
import { parseMilestoneListing } from '../server-response-parsers';
import { MilestoneSettings } from './milestone-settings';

function summary(id: string, title: string, state: MilestoneSummary['state'] = 'open'): MilestoneSummary {
  return {
    id,
    title,
    state,
    named: true,
    duplicate: false,
    rollup: {
      progress: {
        members: 2,
        not_started: 1,
        started: 0,
        awaiting_ci: 0,
        finished: 1,
        completed: 1,
        verified: 0,
        dropped: 0,
        unavailable: [],
      },
      health: state === 'closed' ? 'done' : 'on_track',
      overdue: false,
      risk: [],
      clarity: [],
      open_members: [],
    },
  };
}

const listing = {
  milestones: [
    { id: 'docs', title: 'Documentation Refresh' },
    { id: 'beta', title: 'Public Beta' },
    { id: 'old', title: 'Alpha' },
  ],
  pinned_ids: ['beta'],
};
const summaries = [
  summary('beta', 'Public Beta'),
  summary('docs', 'Documentation Refresh'),
  summary('old', 'Alpha', 'closed'),
];

const render = (props: Parameters<typeof MilestoneSettings>[0]) => String(MilestoneSettings(props));
const cardIds = (html: string) => [...html.matchAll(/data-settings-card-id="([^"]+)"/gu)].map((match) => match[1]);

describe('MilestoneSettings', () => {
  it('HS2-6HP49D keeps the last confirmed scope and draft visible after a failed reread', () => {
    const beta = summary('0000000001', 'Beta'),
      future = summary('0000000002', 'Future');
    const revision = JSON.stringify([beta.id]);
    const focus = workFocusView(
      {
        confirmed: { ids: [beta.id], revision, malformed: false },
        draft: { ids: [future.id], base: revision },
        readError: 'Unavailable',
      },
      [beta, future],
    );
    const html = render({ workFocus: focus });
    expect(html).toContain('AI Work Focus Unavailable');
    expect(html).toContain('Last confirmed focus: Beta');
    expect(html).toContain('Future');
    expect(focus.canApply).toBe(false);
  });

  it('HS2-6HP49D does not label an unusable shared value unrestricted before repair', () => {
    const confirmed = { ids: [], revision: 'invalid', malformed: true };
    expect(render({ workFocus: workFocusView({ confirmed }, []) })).toContain('AI Work Focus Needs Attention');
    expect(render({ workFocus: workFocusView({ confirmed }, []) })).not.toContain('Unrestricted');
    const repaired = workFocusView({ confirmed, draft: { ids: [], base: 'invalid' } }, []);
    expect(render({ workFocus: repaired })).toContain('Unrestricted');
  });

  it('HS2-0QGM8S draws the shared cards in the shared order, open before closed, with the selection', () => {
    const collapsed = render({ projectKey: 'demo', listing, summaries, selectedId: 'beta' });
    expect(cardIds(collapsed)).toEqual(['docs', 'beta']);
    expect(collapsed).toContain('Open Milestones');
    expect(collapsed).toContain('Closed Milestones');
    expect(collapsed).toContain('1 of 2 finished');
    expect(collapsed).toMatch(
      /aria-selected="true"[^>]*data-settings-card-id="beta"|data-settings-card-id="beta"[^>]*aria-selected="true"/u,
    );
    // Settings cards never carry the Milestones view's identity, so its double-click and menu skip them.
    expect(collapsed).not.toContain('data-milestone-id=');
    expect(cardIds(render({ projectKey: 'demo', listing, summaries, closedExpanded: true }))).toEqual([
      'docs',
      'beta',
      'old',
    ]);
  });

  it('HS2-5528EM appends a registry milestone the order listing has not caught up with', () => {
    const html = render({ projectKey: 'demo', listing, summaries: [...summaries, summary('new', 'Stable Release')] });
    expect(cardIds(html)).toEqual(['docs', 'beta', 'new']);
  });

  it('HS2-0QGM8S waits for the registry summaries before drawing cards', () => {
    const html = render({ projectKey: 'demo', listing });
    expect(cardIds(html)).toEqual([]);
    expect(html).toContain('Loading milestones…');
    expect(render({ listing: { milestones: [], pinned_ids: [] } })).toContain('No milestones in this project.');
  });

  it('HS2-YJSB09 puts a pressed pin toggle on each card', () => {
    const html = render({ projectKey: 'demo', listing, summaries });
    expect(html).toMatch(
      /aria-label="Pin Public Beta"[^>]*aria-pressed="true"|aria-pressed="true"[^>]*aria-label="Pin Public Beta"/u,
    );
    expect(html).toMatch(
      /aria-label="Pin Documentation Refresh"[^>]*aria-pressed="false"|aria-pressed="false"[^>]*aria-label="Pin Documentation Refresh"/u,
    );
  });

  it('HS2-G39B4Y gives each card a Pin/Unpin, Edit…, Move, Delete… menu', () => {
    const html = render({ projectKey: 'demo', listing, summaries });
    expect(html).toContain('Actions for Public Beta');
    expect(html).toContain('Actions for Documentation Refresh');
    const beta = html.slice(html.indexOf('Actions for Public Beta'));
    const order = ['Unpin', 'Edit…', 'Move Up', 'Move Down', 'Delete…'].map((label) => beta.indexOf(label));
    expect(order.every((index) => index >= 0)).toBe(true);
    expect([...order].sort((a, b) => a - b)).toEqual(order);
    const docs = html.slice(html.indexOf('Actions for Documentation Refresh'), html.indexOf('Actions for Public Beta'));
    expect(docs).toContain('>Pin<');
    // Two open cards and the collapsed closed one: its menu stays for the toolbar "…" (HS2-S0AC2V).
    for (const action of ['edit-milestone', 'delete-milestone'])
      expect(html.match(new RegExp(`data-action="${action}"`, 'gu'))?.length).toBe(3);
  });

  it('HS2-S0AC2V keeps a collapsed closed milestone menu without drawing its card', () => {
    const html = render({ projectKey: 'demo', listing, summaries });
    expect(html).toContain('data-milestone-order-menu="old"');
    expect(html).not.toContain('data-settings-card-id="old"');
  });
});

// Moved from the retired standalone Milestones view's list test (HS2-CJF9MW).
describe('milestone publication warning (HS2-BXKWB4)', () => {
  const payload = { registry: true, time_zone: 'UTC', milestones: [] };

  it.each(['blocked', 'failed'])('explains a %s publication using the reported status', (state) => {
    const { registrySync } = parseMilestoneListing({
      ...payload,
      registry_sync: { state, detail: 'the synthetic upstream refused the registry' },
    });
    const output = render({ projectKey: 'demo', listing, summaries, publication: registrySync });
    expect(output).toContain(`data-milestone-registry-sync="${state}"`);
    expect(output).toContain('Milestone Publication Needs Attention');
    expect(output).toContain('The synthetic upstream refused the registry.');
    expect(output.includes('Hot Sheet retries on its next sync.')).toBe(state === 'failed');
  });

  it.each(['synced', 'local_only', 'waiting', 'untracked', null])('clears the warning for %s', (state) => {
    const { registrySync } = parseMilestoneListing({
      ...payload,
      registry_sync: state ? { state, detail: 'synthetic outcome' } : undefined,
    });
    expect(render({ projectKey: 'demo', listing, summaries, publication: registrySync })).not.toContain(
      'data-milestone-registry-sync',
    );
  });

  it('refuses malformed publication status fields', () => {
    expect(() => parseMilestoneListing({ ...payload, registry_sync: { state: 'broken' } })).toThrow();
  });
});
