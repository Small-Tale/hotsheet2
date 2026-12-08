import { mount, signal } from 'kerfjs';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { allFeaturesOn, featureSettings, resetFeatureSettings } from '../feature-areas';
import type { HostGaugeReadings } from '../host-gauges';
import { ProjectSidebar, type ProjectSidebarProps } from './project-sidebar';

const reading = (ram: number, ageMs: number, hasReport = true): HostGaugeReadings => ({
  hostName: 'Synthetic host',
  hasReport,
  cpu: { status: 'unavailable' },
  memory: { status: 'live', percent: ram, valueText: `${ram}%` },
  cpuTrend: [],
  report: { ageMs, current: true },
});

const base: ProjectSidebarProps = {
  completedToday: 0,
  inProgress: 0,
  completionTrend: [],
  branch: 'main',
  unpushed: 0,
  uncommitted: 0,
  views: [{ id: 'all', label: 'Queue', count: 1, icon: 'all' }],
  selectedViewId: 'all',
  commandGroupLabel: 'Commands',
  commands: [],
  commandGroupExpanded: true,
  driveRunning: false,
  driveTool: 'claude',
  openCount: 1,
  upNextCount: 0,
  activeCount: 0,
};

let dispose: (() => void) | undefined;
beforeEach(() => {
  featureSettings.value = allFeaturesOn();
});
afterEach(() => {
  dispose?.();
  dispose = undefined;
  document.body.replaceChildren();
  resetFeatureSettings();
});

function mountSidebar(host: HostGaugeReadings) {
  const props = signal<ProjectSidebarProps>({ ...base, live: { callouts: [], host } });
  const root = document.createElement('div');
  document.body.append(root);
  dispose = mount(root, () => ProjectSidebar(props.value));
  return {
    show: (next: HostGaugeReadings) => {
      props.value = { ...base, live: { callouts: [], host: next } };
    },
    box: () => root.querySelector('[data-host-resource-summary="compact"]'),
    pages: () => root.querySelector('[role="tablist"][aria-label="Project sidebar pages"]'),
  };
}

describe('ProjectSidebar compact resource box (HS2-VV21SB)', () => {
  it('morphs each host sample into the same box, so samples neither flicker nor drop hover or focus', () => {
    const sidebar = mountSidebar(reading(50, 0));
    const box = sidebar.box();
    expect(box).not.toBeNull();
    for (const [ram, ageMs] of [
      [50, 1_000],
      [51, 2_000],
      [51, 30_000],
      [12, 0],
    ] as const) {
      sidebar.show(reading(ram, ageMs));
      expect(sidebar.box()).toBe(box);
      expect(box!.isConnected).toBe(true);
      expect(box!.querySelector(`section[aria-label="RAM: ${ram}%"]`)).not.toBeNull();
    }
  });

  it('rebuilds the box once, into the paged sidebar, when the first host report arrives', () => {
    // Before any report the sidebar has one page (HS2-4F4EBG) yet already shows the box with its
    // Unavailable readings; the first report adds the Host Stats page around it. A capture must
    // wait for those pages, not for the Unavailable regions both states share.
    const sidebar = mountSidebar(reading(50, 0, false));
    const before = sidebar.box();
    expect(before).not.toBeNull();
    expect(sidebar.pages()).toBeNull();
    sidebar.show(reading(50, 0));
    expect(sidebar.pages()).not.toBeNull();
    const after = sidebar.box();
    expect(after).not.toBeNull();
    expect(after).not.toBe(before);
    sidebar.show(reading(51, 2_000));
    expect(sidebar.box()).toBe(after);
  });
});
