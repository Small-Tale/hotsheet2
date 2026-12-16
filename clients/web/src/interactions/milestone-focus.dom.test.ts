import { afterEach, describe, expect, it } from 'vitest';

import { MilestoneFocusStrip } from '../components/milestone-focus-strip';
import type { MilestoneFocus, MilestoneFocusView } from '../milestone-focus';
import { wireMilestoneFocus } from './milestone-focus';

const choices = [
  { value: 'all', label: 'All' },
  { value: 'pinned', label: 'Pinned' },
  { value: 'milestone:m1', label: '1.2' },
] as const;

function mountStrip(
  projectId: string,
  current: () => string | undefined,
  view: MilestoneFocusView = 'all',
  currentView: () => string | undefined = () => view,
) {
  const root = document.createElement('div');
  root.innerHTML = String(MilestoneFocusStrip({ projectId, view, value: 'all', choices }));
  document.body.replaceChildren(root);
  const chosen: Array<MilestoneFocus | `${MilestoneFocus}@${MilestoneFocusView}`> = [];
  const dispose = wireMilestoneFocus(root, {
    projectId: current,
    view: currentView,
    choose: (focus, chosenView) => chosen.push(chosenView === 'all' ? focus : `${focus}@${chosenView}`),
  });
  const pick = (value: string) => {
    const radio = root.querySelector<HTMLInputElement>(`input[value="${value}"]`)!;
    radio.checked = true;
    radio.dispatchEvent(new Event('change', { bubbles: true }));
  };
  return { root, chosen, dispose, pick };
}

afterEach(() => {
  document.body.replaceChildren();
});

describe('milestone focus strip wiring (HS2-HC6CVE)', () => {
  it('reports each chosen focus, in order, including a return to All', () => {
    const strip = mountStrip('p1', () => 'p1');
    expect(strip.root.querySelector('[role="radiogroup"]')?.getAttribute('aria-label')).toBe('Milestone focus');
    expect(strip.root.querySelector<HTMLInputElement>('input[value="all"]')?.checked).toBe(true);
    strip.pick('pinned');
    strip.pick('milestone:m1');
    strip.pick('all');
    expect(strip.chosen).toEqual(['pinned', 'milestone:m1', 'all']);
    strip.dispose();
    strip.pick('pinned');
    expect(strip.chosen).toHaveLength(3);
  });

  it('ignores a strip another project rendered and a change that unchecks', () => {
    let current: string | undefined = 'p2';
    const strip = mountStrip('p1', () => current);
    strip.pick('pinned');
    current = undefined;
    strip.pick('pinned');
    expect(strip.chosen).toEqual([]);
    current = 'p1';
    const radio = strip.root.querySelector<HTMLInputElement>('input[value="pinned"]')!;
    radio.checked = false;
    radio.dispatchEvent(new Event('change', { bubbles: true }));
    expect(strip.chosen).toEqual([]);
    strip.dispose();
  });

  it('gives each project its own radio group name, the same in every view (HS2-FTX6RC)', () => {
    const one = String(MilestoneFocusStrip({ projectId: 'p1', view: 'all', value: 'all', choices }));
    const two = String(MilestoneFocusStrip({ projectId: 'p2', view: 'all', value: 'all', choices }));
    const trash = String(MilestoneFocusStrip({ projectId: 'p1', view: 'trash', value: 'all', choices }));
    expect(one).toContain('name="milestone-focus:p1"');
    expect(two).toContain('name="milestone-focus:p2"');
    expect(trash).toContain('name="milestone-focus:p1"');
    expect(trash).toContain('data-milestone-focus-view="trash"');
  });

  it('reports the strip view with each choice and ignores a strip another view rendered (HS2-FTX6RC)', () => {
    let currentView: string | undefined = 'custom:mine';
    const strip = mountStrip(
      'p1',
      () => 'p1',
      'custom:mine',
      () => currentView,
    );
    strip.pick('pinned');
    expect(strip.chosen).toEqual(['pinned@custom:mine']);
    currentView = 'backlog';
    strip.pick('milestone:m1');
    currentView = undefined;
    strip.pick('all');
    expect(strip.chosen).toEqual(['pinned@custom:mine']);
    currentView = 'custom:mine';
    strip.pick('all');
    expect(strip.chosen).toEqual(['pinned@custom:mine', 'all@custom:mine']);
    strip.dispose();
  });
});
