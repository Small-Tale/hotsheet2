import { signal } from 'kerfjs';
import { Plus } from 'lucide';
import { describe, expect, it, vi } from 'vitest';

import type { ConfirmationOptions } from '../confirmation';
import type { MinimizedDialogItem, MinimizedDialogKind } from '../minimized-dialogs';
import { createMinimizedDialogs } from './minimized-dialogs';

interface FakeKind extends MinimizedDialogKind {
  list: MinimizedDialogItem[];
  log: string[];
}

function fakeKind(
  kind: string,
  log: string[],
  list: Omit<MinimizedDialogItem, 'kind' | 'label' | 'shortLabel' | 'icon'>[],
): FakeKind {
  const items = list.map((entry) => ({
    ...entry,
    kind,
    label: entry.id,
    shortLabel: entry.id,
    icon: { icon: Plus, name: 'plus' },
  }));
  const fake: FakeKind = {
    kind,
    list: items,
    log,
    items: (tab) => fake.list.filter((entry) => entry.id.startsWith(`${tab}:`)),
    restore: (ids) => {
      log.push(`restore ${kind} ${ids.join(',')}`);
      fake.list = fake.list.filter((entry) => !ids.includes(entry.id));
      return Promise.resolve(ids.length > 0);
    },
    discard: (ids) => {
      log.push(`discard ${kind} ${ids.join(',')}`);
      fake.list = fake.list.filter((entry) => !ids.includes(entry.id));
    },
    dispose: (projectIds) => {
      log.push(`dispose ${kind} ${projectIds.join(',')}`);
    },
  };
  return fake;
}

function harness(options: { confirm?: boolean } = {}) {
  const log: string[] = [];
  const readers = fakeKind('ticket-reader', log, [
      { id: 'a:r1', minimizedAt: 1 },
      { id: 'a:r2', minimizedAt: 3, draft: 'Unsent note' },
      { id: 'b:r3', minimizedAt: 2 },
    ]),
    composer = fakeKind('new-ticket', log, [{ id: 'a:new', minimizedAt: 2, draft: 'Unsaved ticket' }]);
  const selectedProjectId = signal('a'),
    questions: ConfirmationOptions[] = [];
  let menus = 0;
  let onConfirm: (() => void) | undefined;
  const controller = createMinimizedDialogs({
    kinds: [readers, composer],
    selectedProjectId,
    confirm: (question) => {
      questions.push(question);
      onConfirm?.();
      return Promise.resolve(options.confirm ?? true);
    },
    openMinimizedMenu: () => {
      menus += 1;
    },
  });
  return {
    controller,
    readers,
    composer,
    selectedProjectId,
    questions,
    log,
    menus: () => menus,
    whileConfirming: (run: () => void) => {
      onConfirm = run;
    },
  };
}

describe('the minimized dialogs controller (HS2-3JR0ZH)', () => {
  it('lists every kind of the current tab oldest first', () => {
    const h = harness();
    expect(h.controller.items().map((item) => [item.kind, item.id])).toEqual([
      ['ticket-reader', 'a:r1'],
      ['new-ticket', 'a:new'],
      ['ticket-reader', 'a:r2'],
    ]);
    h.selectedProjectId.value = 'b';
    expect(h.controller.items().map((item) => item.id)).toEqual(['b:r3']);
  });

  it('routes Restore to the owning kind and ignores unknown or other-tab ids', async () => {
    const h = harness();
    expect(await h.controller.restore('a:new')).toBe(true);
    expect(await h.controller.restore('b:r3')).toBe(false);
    expect(await h.controller.restore('missing')).toBe(false);
    expect(h.log).toEqual(['restore new-ticket a:new']);
  });

  it('restores all kinds, the kind with the newest item last', async () => {
    const h = harness();
    expect(await h.controller.restoreAll()).toBe(true);
    expect(h.log).toEqual(['restore new-ticket a:new', 'restore ticket-reader a:r1,a:r2']);
    expect(h.controller.items()).toEqual([]);
    expect(await h.controller.restoreAll()).toBe(false);
  });

  it('asks before Close All discards drafts, then discards each kind', async () => {
    const h = harness();
    expect(await h.controller.closeAll()).toBe(true);
    expect(h.questions).toHaveLength(1);
    expect(h.questions[0]).toMatchObject({
      title: 'Close 3 minimized tickets?',
      message: '2 of them have unsent text that will be discarded.',
    });
    expect(h.log).toEqual(['discard ticket-reader a:r1,a:r2', 'discard new-ticket a:new']);
    expect(await h.controller.closeAll()).toBe(false);
  });

  it('keeps everything when Close All is cancelled', async () => {
    const h = harness({ confirm: false });
    expect(await h.controller.closeAll()).toBe(false);
    expect(h.log).toEqual([]);
    expect(h.controller.items()).toHaveLength(3);
  });

  it('closes without asking when nothing holds a draft', async () => {
    const h = harness();
    h.selectedProjectId.value = 'b';
    expect(await h.controller.closeAll()).toBe(true);
    expect(h.questions).toEqual([]);
    expect(h.log).toEqual(['discard ticket-reader b:r3']);
  });

  it('leaves minimized AI prompts listed through Close All, asking only about the rest (HS2-Y1MACR)', async () => {
    const log: string[] = [];
    const prompts = fakeKind('ai-prompt', log, [
        { id: 'a:question', minimizedAt: 0, draft: 'Needs answer', keepOnCloseAll: true },
      ]),
      readers = fakeKind('ticket-reader', log, [{ id: 'a:r1', minimizedAt: 1 }]),
      questions: ConfirmationOptions[] = [];
    const controller = createMinimizedDialogs({
      kinds: [readers, prompts],
      selectedProjectId: signal('a'),
      confirm: (question) => {
        questions.push(question);
        return Promise.resolve(true);
      },
    });
    // The prompt's "Needs answer" badge is not a draft Close All would lose.
    expect(await controller.closeAll()).toBe(true);
    expect(questions).toEqual([]);
    expect(log).toEqual(['discard ticket-reader a:r1']);
    expect(controller.items().map((item) => item.id)).toEqual(['a:question']);
    // Only prompts left: Close All has nothing to close.
    expect(await controller.closeAll()).toBe(false);
    expect(await controller.restoreAll()).toBe(true);
    expect(log.at(-1)).toBe('restore ai-prompt a:question');
  });

  it('leaves an item minimized while the question was open', async () => {
    const h = harness();
    h.whileConfirming(() => {
      h.composer.list = [
        ...h.composer.list,
        {
          id: 'a:late',
          kind: 'new-ticket',
          label: 'late',
          shortLabel: 'late',
          icon: { icon: Plus, name: 'plus' },
          minimizedAt: 9,
        },
      ];
    });
    await h.controller.closeAll();
    expect(h.controller.items().map((item) => item.id)).toEqual(['a:late']);
  });

  it('restores the only item from the keyboard, or opens the menu for several', async () => {
    const h = harness();
    h.controller.restoreOrList();
    expect(h.menus()).toBe(1);
    h.selectedProjectId.value = 'b';
    h.controller.restoreOrList();
    await Promise.resolve();
    expect(h.log).toEqual(['restore ticket-reader b:r3']);
    h.controller.restoreOrList();
    expect(h.menus()).toBe(1);
  });

  it('disposes closed project tabs in every kind', () => {
    const h = harness();
    h.controller.disposeProjects(['a']);
    expect(h.log).toEqual(['dispose ticket-reader a', 'dispose new-ticket a']);
  });
});

describe('the minimized dialogs controller on cross-project pages (HS2-G5AD9Z)', () => {
  function crossHarness(options: { openable?: boolean } = {}) {
    const log: string[] = [];
    const readers = fakeKind('ticket-reader', log, [
        { id: 'a:r1', minimizedAt: 1 },
        { id: 'b:r2', minimizedAt: 2, draft: 'Unsent note' },
      ]),
      prompts: FakeKind = {
        ...fakeKind('ai-prompt', log, [{ id: 'question:q', minimizedAt: 0, projectId: 'b', keepOnCloseAll: true }]),
        scope: 'app',
      };
    // App-scope items ignore the tab.
    prompts.items = () => prompts.list;
    const selectedProjectId = signal('a'),
      crossProject = signal(true),
      opened: string[] = [];
    const controller = createMinimizedDialogs({
      kinds: [readers, prompts],
      selectedProjectId,
      confirm: () => Promise.resolve(true),
      crossProject: () => crossProject.value,
      projects: () => [
        { id: 'a', label: 'Alpha' },
        { id: 'b', label: 'Beta' },
      ],
      openProject: (projectId) => {
        opened.push(projectId);
        if (options.openable === false) return Promise.resolve(false);
        selectedProjectId.value = projectId;
        crossProject.value = false;
        return Promise.resolve(true);
      },
    });
    return { controller, readers, prompts, log, opened, crossProject, selectedProjectId };
  }

  it('groups every open project, its prompts under it', () => {
    const h = crossHarness();
    expect(h.controller.groups().map((group) => [group.label, group.items.map((entry) => entry.id)])).toEqual([
      ['Alpha', ['a:r1']],
      ['Beta', ['question:q', 'b:r2']],
    ]);
  });

  it('opens the owning project before restoring a tab item, then the project page lists the rest', async () => {
    const h = crossHarness();
    expect(await h.controller.restore('b:r2')).toBe(true);
    expect(h.opened).toEqual(['b']);
    expect(h.log).toEqual(['restore ticket-reader b:r2']);
    expect(h.controller.items().map((entry) => entry.id)).toEqual(['question:q']);
  });

  it('restores an AI prompt in place, without leaving the cross-project page', async () => {
    const h = crossHarness();
    expect(await h.controller.restore('question:q')).toBe(true);
    expect(h.opened).toEqual([]);
    expect(h.log).toEqual(['restore ai-prompt question:q']);
    expect(h.crossProject.value).toBe(true);
  });

  it('restores nothing when the owning project cannot open, or the id is unknown', async () => {
    const h = crossHarness({ openable: false });
    expect(await h.controller.restore('a:r1')).toBe(false);
    expect(await h.controller.restore('missing')).toBe(false);
    expect(h.opened).toEqual(['a']);
    expect(h.log).toEqual([]);
  });

  it('offers no Restore All or Close All across projects, and keeps them on project pages', async () => {
    const h = crossHarness();
    expect(await h.controller.restoreAll()).toBe(false);
    expect(await h.controller.closeAll()).toBe(false);
    expect(h.log).toEqual([]);
    h.crossProject.value = false;
    expect(await h.controller.closeAll()).toBe(true);
    expect(h.log).toEqual(['discard ticket-reader a:r1']);
  });

  it('restores the only item across projects from the keyboard', async () => {
    const h = crossHarness();
    h.readers.list = [];
    h.prompts.list = [];
    h.controller.restoreOrList();
    expect(h.log).toEqual([]);
    h.readers.list = [
      {
        id: 'b:r9',
        kind: 'ticket-reader',
        label: 'r9',
        shortLabel: 'r9',
        icon: { icon: Plus, name: 'plus' },
        minimizedAt: 1,
      },
    ];
    h.controller.restoreOrList();
    await vi.waitFor(() => {
      expect(h.log).toEqual(['restore ticket-reader b:r9']);
    });
    expect(h.opened).toEqual(['b']);
  });
});
