// HS2-49RW6Q: with a list key, list rows and column cards render through keyed `each()` lists. An app
// render that changes no ticket leaves every row node untouched, while a changed ticket still updates
// its own row. The props are rebuilt fresh on every pass, as the workspace surface builds them.
import { mount, signal } from 'kerfjs';
import { html } from 'kerfjs/html';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { allFeaturesOn, featureSettings, featureSettingsView, resetFeatureSettings } from '../feature-areas';
import { resetTicketRowItemInterners } from '../ticket-row-items';
import { TicketBoard } from './ticket-board';
import { TicketList } from './ticket-list';
import type { TicketRowProps } from './ticket-row';

// TicketRow formats its number once per render, so these calls count row template renders by slug.
const rendered = vi.hoisted(() => [] as string[]);
vi.mock('../ticket-display-number', async (original) => {
  const actual = await original<typeof import('../ticket-display-number')>();
  return {
    ...actual,
    ticketDisplayNumber: (slug: string, provider?: string) => {
      rendered.push(slug);
      return actual.ticketDisplayNumber(slug, provider);
    },
  };
});

interface Seed {
  slug: string;
  title?: string;
  status?: TicketRowProps['status'];
  group?: string;
  selected?: boolean;
  latestConfidence?: number;
}

const props = (seed: Seed): TicketRowProps => ({
  slug: seed.slug,
  qualifiedId: `synthetic:${seed.slug}`,
  title: seed.title ?? `Synthetic ticket ${seed.slug}`,
  status: seed.status ?? 'not_started',
  priority: 'default',
  category: 'task',
  tags: ['synthetic'],
  group: seed.group,
  selected: seed.selected,
  latestConfidence: seed.latestConfidence,
});

let dispose: (() => void) | undefined;
let observer: MutationObserver | undefined;
beforeEach(() => {
  featureSettings.value = allFeaturesOn();
  rendered.length = 0;
});
/** The slugs whose row templates ran since the last call. */
function renderedSince() {
  const slugs = [...new Set(rendered)].sort();
  rendered.length = 0;
  return slugs;
}
afterEach(() => {
  dispose?.();
  dispose = undefined;
  observer?.disconnect();
  observer = undefined;
  document.body.replaceChildren();
  resetFeatureSettings();
  resetTicketRowItemInterners();
});

/** Mounts a render that also reads an unrelated signal, the way an AI turn's progress re-renders the app. */
function mountRender(render: () => ReturnType<typeof TicketList>) {
  const unrelated = signal(0);
  const root = document.createElement('div');
  document.body.append(root);
  // The unrelated value renders outside the collection, so only the app pass changes.
  dispose = mount(root, () => html`<div><span data-unrelated>${String(unrelated.value)}</span>${render()}</div>`);
  return { root, unrelated };
}

function rowNode(root: ParentNode, slug: string) {
  const node = root.querySelector<HTMLElement>(`[data-key="ticket:synthetic:${slug}"]`);
  if (!node) throw new Error(`no row for ${slug}`);
  return node;
}

/** Mutation records under each row container, by slug. */
function watchRows(root: HTMLElement) {
  const records: MutationRecord[] = [];
  observer = new MutationObserver((batch) => records.push(...batch));
  observer.observe(root, { subtree: true, childList: true, attributes: true, characterData: true });
  return {
    touched: () => {
      records.push(...observer!.takeRecords());
      const slugs = new Set<string>();
      for (const record of records) {
        const target = record.target instanceof Element ? record.target : record.target.parentElement;
        const container = target?.closest<HTMLElement>('[data-component="ticket-list-row-container"]');
        const slug = container?.querySelector<HTMLElement>('[data-ticket-slug]')?.dataset.ticketSlug;
        if (slug) slugs.add(slug);
      }
      return [...slugs].sort();
    },
    clear: () => {
      observer!.takeRecords();
      records.length = 0;
    },
  };
}

describe('HS2-49RW6Q keyed ticket list rows', () => {
  it('leaves every row untouched on an unrelated render and updates only a changed row', () => {
    const seeds = signal<Seed[]>(Array.from({ length: 6 }, (_, index) => ({ slug: `HS2-${index + 1}` })));
    const { root, unrelated } = mountRender(() =>
      TicketList({ tickets: seeds.value.map(props), label: 'Project Tickets', listKey: 'workspace' }),
    );
    const before = seeds.value.map((seed) => rowNode(root, seed.slug));
    expect(root.innerHTML).toContain('<!--kf-list:');
    expect(renderedSince()).toHaveLength(6);
    const watch = watchRows(root);

    unrelated.value += 1;
    expect(root.querySelector('[data-unrelated]')?.textContent).toBe('1');
    expect(renderedSince()).toEqual([]);
    expect(watch.touched()).toEqual([]);
    expect(seeds.value.map((seed) => rowNode(root, seed.slug))).toEqual(before);

    watch.clear();
    seeds.value = seeds.value.map((seed) => (seed.slug === 'HS2-3' ? { ...seed, title: 'Renamed synthetic' } : seed));
    expect(renderedSince()).toEqual(['HS2-3']);
    expect(watch.touched()).toEqual(['HS2-3']);
    expect(rowNode(root, 'HS2-3').querySelector('.ticket-list-row__title')?.textContent).toBe('Renamed synthetic');
    expect(seeds.value.map((seed) => rowNode(root, seed.slug))).toEqual(before);

    // Selection is a row change too, and the next unrelated pass is quiet again.
    watch.clear();
    seeds.value = seeds.value.map((seed) => (seed.slug === 'HS2-5' ? { ...seed, selected: true } : seed));
    expect(renderedSince()).toEqual(['HS2-5']);
    expect(watch.touched()).toEqual(['HS2-5']);
    expect(rowNode(root, 'HS2-5').dataset.rowSelected).toBe('true');
    watch.clear();
    unrelated.value += 1;
    expect(renderedSince()).toEqual([]);
    expect(watch.touched()).toEqual([]);
  });

  it('keeps row nodes through reorder, removal and insertion, and updates list edges', () => {
    const seeds = signal<Seed[]>([{ slug: 'HS2-1' }, { slug: 'HS2-2' }, { slug: 'HS2-3' }]);
    const { root } = mountRender(() => TicketList({ tickets: seeds.value.map(props), listKey: 'workspace' }));
    const [one, two, three] = ['HS2-1', 'HS2-2', 'HS2-3'].map((slug) => rowNode(root, slug));
    const edge = (slug: string) => rowNode(root, slug).querySelector<HTMLElement>('[data-ticket-slug]')!;
    const order = () =>
      [...root.querySelectorAll<HTMLElement>('[data-ticket-slug]')].map((node) => node.dataset.ticketSlug);

    seeds.value = [{ slug: 'HS2-3' }, { slug: 'HS2-1' }, { slug: 'HS2-2' }];
    expect(order()).toEqual(['HS2-3', 'HS2-1', 'HS2-2']);
    expect([rowNode(root, 'HS2-1'), rowNode(root, 'HS2-2'), rowNode(root, 'HS2-3')]).toEqual([one, two, three]);
    // The moved row's rounded edge follows its new position.
    expect(edge('HS2-3').outerHTML).toEqual(expect.stringContaining('start'));

    seeds.value = [{ slug: 'HS2-1' }, { slug: 'HS2-4' }];
    expect(order()).toEqual(['HS2-1', 'HS2-4']);
    expect(rowNode(root, 'HS2-1')).toBe(one);

    seeds.value = [];
    expect(order()).toEqual([]);
    seeds.value = [{ slug: 'HS2-5' }];
    expect(order()).toEqual(['HS2-5']);
  });

  it('keeps grouped rows untouched and updates group selection presentation on its members', () => {
    const seeds = signal<Seed[]>([
      { slug: 'HS2-1' },
      { slug: 'HS2-2', group: 'Release 2.0' },
      { slug: 'HS2-3', group: 'Release 2.0' },
      { slug: 'HS2-4' },
    ]);
    const { root, unrelated } = mountRender(() =>
      TicketList({ tickets: seeds.value.map(props), listKey: 'workspace' }),
    );
    expect(root.querySelector('[data-component="ticket-list"]')?.getAttribute('data-grouped')).toBe('true');
    const watch = watchRows(root);
    renderedSince();
    unrelated.value += 1;
    expect(renderedSince()).toEqual([]);
    expect(watch.touched()).toEqual([]);

    watch.clear();
    seeds.value = seeds.value.map((seed) => (seed.group ? { ...seed, selected: true } : seed));
    expect(renderedSince()).toEqual(['HS2-2', 'HS2-3']);
    expect(watch.touched()).toEqual(['HS2-2', 'HS2-3']);
    for (const slug of ['HS2-2', 'HS2-3']) {
      expect(rowNode(root, slug).dataset.rowSelected).toBe('true');
      // An all-selected group carries the highlight, so the rows do not paint it themselves.
      expect(rowNode(root, slug).dataset.rowPaintedSelected).toBeUndefined();
    }
  });

  it('re-renders cached rows when the confidence feature, read inside a row, changes', () => {
    const seeds = signal<Seed[]>([{ slug: 'HS2-1', status: 'completed', latestConfidence: 80 }]);
    const { root } = mountRender(() => TicketList({ tickets: seeds.value.map(props), listKey: 'workspace' }));
    expect(root.querySelector('[data-confidence-badge]')).not.toBeNull();
    featureSettings.value = featureSettingsView({ confidence: false });
    expect(root.querySelector('[data-confidence-badge]')).toBeNull();
    featureSettings.value = allFeaturesOn();
    expect(root.querySelector('[data-confidence-badge]')).not.toBeNull();
  });

  it('renders two keyed collections and unkeyed ones side by side in one mount', () => {
    const seeds = signal<Seed[]>([{ slug: 'HS2-1' }, { slug: 'HS2-2', group: 'Release 2.0' }]);
    const { root, unrelated } = mountRender(
      () =>
        html`${TicketList({ tickets: seeds.value.map(props), listKey: 'workspace' })}${TicketList({
          tickets: seeds.value.map(props),
          listKey: 'terminal-rail',
        })}${TicketList({ tickets: seeds.value.map(props) })}${TicketList({ tickets: seeds.value.map(props) })}`,
    );
    expect(root.querySelectorAll('[data-key="ticket:synthetic:HS2-1"]')).toHaveLength(4);
    renderedSince();
    unrelated.value += 1;
    // Only the two unkeyed lists run their row templates again.
    expect(rendered.filter((slug) => slug === 'HS2-1')).toHaveLength(2);
    seeds.value = [...seeds.value, { slug: 'HS2-3' }];
    expect(root.querySelectorAll('[data-key="ticket:synthetic:HS2-3"]')).toHaveLength(4);
  });
});

describe('HS2-49RW6Q keyed board column cards', () => {
  const columns = (seeds: Seed[]) => [
    { id: 'not-started', title: 'Not Started', tickets: seeds.filter((seed) => seed.status !== 'started').map(props) },
    { id: 'started', title: 'Started', tickets: seeds.filter((seed) => seed.status === 'started').map(props) },
  ];

  it('leaves cards untouched on an unrelated render and moves a changed card between columns', () => {
    const seeds = signal<Seed[]>([
      { slug: 'HS2-1' },
      { slug: 'HS2-2', group: 'Release 2.0' },
      { slug: 'HS2-3', group: 'Release 2.0' },
      { slug: 'HS2-4', status: 'started' },
    ]);
    const { root, unrelated } = mountRender(() =>
      TicketBoard({ columns: columns(seeds.value), label: 'Project board', listKey: 'workspace' }),
    );
    const card = (slug: string) => rowNode(root, slug);
    const column = (slug: string) =>
      card(slug).closest<HTMLElement>('[data-component="ticket-board-column"]')?.dataset.columnId;
    const before = ['HS2-1', 'HS2-2', 'HS2-3', 'HS2-4'].map(card);
    const watch = watchRows(root);
    renderedSince();

    unrelated.value += 1;
    expect(renderedSince()).toEqual([]);
    expect(watch.touched()).toEqual([]);
    expect(['HS2-1', 'HS2-2', 'HS2-3', 'HS2-4'].map(card)).toEqual(before);

    watch.clear();
    seeds.value = seeds.value.map((seed) => (seed.slug === 'HS2-4' ? { ...seed, title: 'Renamed card' } : seed));
    expect(renderedSince()).toEqual(['HS2-4']);
    expect(watch.touched()).toEqual(['HS2-4']);
    expect(card('HS2-4').querySelector('.ticket-list-row__title')?.textContent).toBe('Renamed card');

    seeds.value = seeds.value.map((seed) => (seed.slug === 'HS2-1' ? { ...seed, status: 'started' } : seed));
    expect(column('HS2-1')).toBe('started');
    expect(column('HS2-2')).toBe('not-started');
    expect(card('HS2-2')).toBe(before[1]);
  });
});
