import { mount } from 'kerfjs';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { ScheduleView } from '../command-schedules';
import { CommandScheduleDialog } from '../components/command-schedule-dialog';
import type { Project } from '../interactions/types';
import { defined } from '../test-defined';
import { createCommandSchedulesController } from './command-schedules';

/** Pending schedule reads, answered by each test in the order it chooses. */
const server = vi.hoisted(() => ({
  reads: [] as Array<{ checkout: string; answer: (views: unknown[]) => void; fail: (reason: unknown) => void }>,
  previews: 0,
}));

vi.mock('../api', async (original) => {
  const actual = await original<typeof import('../api')>();
  return {
    ...actual,
    Api: class extends actual.Api {
      override commandSchedules = (checkout: string) =>
        new Promise<ScheduleView[]>((resolve, reject) => {
          server.reads.push({
            checkout,
            answer: (views) => {
              resolve(views as ScheduleView[]);
            },
            fail: reject,
          });
        });
      override previewCommandSchedule = () => {
        server.previews += 1;
        return Promise.resolve({ next_runs: [] });
      };
      override saveCommandSchedule = () => Promise.reject(new Error('schedule store refused the save'));
      override deleteCommandSchedule = () => Promise.reject(new Error('schedule store refused deletion'));
    },
  };
});

const saved: ScheduleView = {
  schedule: {
    command_id: 'review',
    time_zone: 'UTC',
    local_time: '09:00',
    paused: false,
    recurrence: { kind: 'selected_dates', dates: ['2027-03-10', '2027-03-01/2027-03-03'] },
  },
  next_runs: ['2027-03-01T09:00:00Z'],
  history: [],
};

afterEach(() => {
  server.reads.length = 0;
  server.previews = 0;
});

describe('command schedule controller open (HS2-D81J9F)', () => {
  it.each(['before', 'after'] as const)(
    'opens the saved schedule when the activation read answers %s the selected read',
    async (order) => {
      const current = { id: 'p1', apiPath: '/api/p1' } as Project;
      const controller = createCommandSchedulesController(() => current);
      // The project's activation read is still in flight when Schedule is chosen.
      const activation = controller.refresh(current, true);
      const opening = controller.open('review');
      expect(server.reads.map((read) => read.checkout)).toEqual(['p1', 'p1']);
      const [activationRead, selectedRead] = server.reads;
      if (order === 'before') {
        defined(activationRead).answer([]);
        await activation;
      }
      expect(controller.viewsByProject.value.p1).toBeUndefined();
      expect(controller.draft.value).toBeUndefined();
      expect(controller.openCommandId.value).toBeUndefined();

      defined(selectedRead).answer([saved]);
      await opening;
      expect(controller.openCommandId.value).toBe('review');
      expect(controller.currentView()).toEqual(saved);
      expect(controller.draft.value).toMatchObject({
        scheduleType: 'repeating',
        repeats: 'selected_dates',
        selectedDates: '2027-03-10, 2027-03-01 - 2027-03-03',
      });
      expect(controller.preview.value).toEqual(saved.next_runs);
      // A saved schedule shows its stored runs; no new-schedule preview is requested.
      expect(server.previews).toBe(0);
      if (order === 'after') {
        defined(activationRead).answer([]);
        await activation;
      }
      expect(controller.currentView()).toEqual(saved);
    },
  );

  it('opens at once from loaded schedules, then again for a new command after close', async () => {
    const current = { id: 'p1', apiPath: '/api/p1' } as Project;
    const controller = createCommandSchedulesController(() => current);
    const loading = controller.refresh(current);
    defined(server.reads[0]).answer([saved]);
    await loading;
    void controller.open('review');
    expect(controller.openCommandId.value).toBe('review');
    expect(controller.draft.value?.repeats).toBe('selected_dates');
    controller.close();
    expect(controller.draft.value).toBeUndefined();
    void controller.open('triage');
    expect(controller.openCommandId.value).toBe('triage');
    expect(controller.draft.value?.scheduleType).toBe('once');
    expect(server.reads).toHaveLength(1);
  });

  it('opens a new schedule when the read fails, and abandons an open closed or replaced while it waits', async () => {
    const current = { id: 'p1', apiPath: '/api/p1' } as Project;
    const controller = createCommandSchedulesController(() => current);
    // Closed while waiting: nothing opens when the read answers.
    const closed = controller.open('review');
    controller.close();
    defined(server.reads[0]).answer([saved]);
    await closed;
    expect(controller.openCommandId.value).toBeUndefined();
    expect(controller.draft.value).toBeUndefined();

    const other = createCommandSchedulesController(() => current);
    // A second open while the first waits wins.
    const first = other.open('review');
    const second = other.open('triage');
    defined(server.reads[1]).fail(new Error('scheduler unavailable'));
    defined(server.reads[2]).fail(new Error('scheduler unavailable'));
    await Promise.all([first, second]);
    expect(other.openCommandId.value).toBe('triage');
    expect(other.draft.value?.scheduleType).toBe('once');
    expect(other.error.value).toBe('');
  });

  it('abandons the open when the project changes while it waits', async () => {
    let current = { id: 'p1', apiPath: '/api/p1' } as Project;
    const controller = createCommandSchedulesController(() => current);
    const opening = controller.open('review');
    current = { id: 'p2', apiPath: '/api/p2' } as Project;
    defined(server.reads[0]).answer([saved]);
    await opening;
    expect(controller.openCommandId.value).toBeUndefined();
    expect(controller.draft.value).toBeUndefined();
  });
});

it('keeps schedule re-read, save and delete errors in the dialog while preserving the draft (HS2-T849FW)', async () => {
  const current = { id: 'p1', apiPath: '/api/p1' } as Project;
  const controller = createCommandSchedulesController(() => current);
  const loading = controller.refresh();
  defined(server.reads[0]).answer([saved]);
  await loading;
  await controller.open('review');
  const draft = controller.draft.value;
  expect(draft).toBeDefined();

  const root = document.createElement('div');
  document.body.append(root);
  const dispose = mount(root, () =>
    CommandScheduleDialog({
      draft: controller.draft.value,
      saved: controller.currentView(),
      busy: controller.busy.value,
      error: controller.error.value,
    }),
  );
  const alert = () => root.querySelector('[role="alert"]')?.textContent;

  try {
    expect(alert()).toBeUndefined();
    const refreshing = controller.refresh();
    defined(server.reads[1]).fail('schedule store could not be read');
    await refreshing;
    expect(alert()).toContain('schedule store could not be read');
    expect(controller.currentView()).toEqual(saved);

    await controller.save();
    expect(alert()).toContain('schedule store refused the save');
    expect(alert()).not.toContain('schedule store could not be read');
    expect(controller.busy.value).toBe(false);

    await controller.remove();
    expect(alert()).toContain('schedule store refused deletion');
    expect(alert()).not.toContain('schedule store refused the save');
    expect(controller.openCommandId.value).toBe('review');
    expect(controller.draft.value).toBe(draft);
    expect(controller.currentView()).toEqual(saved);
    expect(controller.busy.value).toBe(false);
  } finally {
    dispose();
    root.remove();
  }
});
