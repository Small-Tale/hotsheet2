import { describe, expect, it } from 'vitest';

import type { MilestoneSummary } from '../api';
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
    for (const action of ['edit-milestone', 'delete-milestone'])
      expect(html.match(new RegExp(`data-action="${action}"`, 'gu'))?.length).toBe(2);
  });
});
