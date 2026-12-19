import { signal } from 'kerfjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { defined } from '../test-defined';
import { ticketDropTarget } from '../ticket-drop-target';
import { type ShellAndGlobalInteractionsDependencies, wireShellAndGlobalInteractions } from './shell-and-global';

interface Registration {
  event: string;
  selector: string;
  handle: (event: Event, target: Element) => unknown;
}
const registrations = vi.hoisted(() => [] as Registration[]);
vi.mock('kerfjs', async (original) => ({
  ...(await original<typeof import('kerfjs')>()),
  delegate: (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    registrations.push({ event, selector, handle });
    return () => undefined;
  },
  delegateCapture: () => () => undefined,
}));
vi.mock('../components/context-menu-dismissal', () => ({ wireContextMenuDismissal: () => () => undefined }));

const STATUS_TARGETS = '[data-ticket-drop-status], [data-ticket-drop-action], [data-ticket-drop-project]';
const UNGROUP_TARGET = '[data-ticket-drop-ungroup="true"]';
const source = { id: 'local', name: 'Local' } as never;

/** A board column, or a child of one, as far as the drag handlers read it. */
function element(dataset: Record<string, string>, parent?: FakeElement): FakeElement {
  const node: FakeElement = {
    dataset,
    parent,
    closest(selector: string) {
      for (let at: FakeElement | undefined = node; at; at = at.parent)
        if (selector.includes('ticket-drop-group') && at.dataset.ticketDropGroup !== undefined) return at;
      return null;
    },
    matches: () => false,
    contains: () => true,
  };
  return node;
}
interface FakeElement {
  dataset: Record<string, string | undefined>;
  parent?: FakeElement;
  closest: (selector: string) => FakeElement | null;
  matches: (selector: string) => boolean;
  contains: (other: unknown) => boolean;
}
function dragEvent(type: string, target: FakeElement) {
  const transfer = { dropEffect: 'none' };
  return { type, target, dataTransfer: transfer, defaultPrevented: false, preventDefault: vi.fn() };
}
function handlers(event: string, selector: string) {
  return registrations.filter((item) => item.event === event && item.selector === selector);
}

describe('ticket drop targets accept on dragenter (HS2-SSD28G)', () => {
  let dependencies: ShellAndGlobalInteractionsDependencies;
  beforeEach(() => {
    registrations.length = 0;
    ticketDropTarget.value = undefined;
    vi.stubGlobal('window', { addEventListener: vi.fn(), matchMedia: () => ({ matches: false }) });
    vi.stubGlobal('document', { body: {}, addEventListener: vi.fn() });
    const known: Record<string, unknown> = {
      draggedTickets: undefined,
      project: () => source,
      projects: signal([source]),
      tickets: signal([{ slug: 'HS2-A', qualified_id: 'git:a', status: 'not_started', group: 'G1' }]),
      selectedTicketKeys: signal([]),
      ticketGroups: { disabledReason: () => undefined, setGroup: vi.fn() },
    };
    // Every other dependency is only read when its own interaction runs.
    dependencies = new Proxy(known, {
      get: (target, key: string) => (key in target ? target[key] : Object.assign(vi.fn(), { value: undefined })),
      set: (target, key: string, value) => {
        target[key] = value;
        return true;
      },
    }) as unknown as ShellAndGlobalInteractionsDependencies;
    wireShellAndGlobalInteractions(dependencies);
  });
  afterEach(() => vi.unstubAllGlobals());

  it('registers dragenter beside dragover for the status, action and project targets and the ungroup zone', () => {
    expect(handlers('dragenter', STATUS_TARGETS)).toHaveLength(1);
    expect(handlers('dragover', STATUS_TARGETS)).toHaveLength(1);
    expect(handlers('dragenter', UNGROUP_TARGET)).toHaveLength(1);
    expect(handlers('dragover', UNGROUP_TARGET)).toHaveLength(1);
  });

  it('accepts an OS file drag onto a project tab on the enter alone (HS2-1CW64N)', () => {
    const [enter] = handlers('dragenter', '[data-ticket-drop-project]'),
      [over] = handlers('dragover', '[data-ticket-drop-project]');
    expect(enter?.handle).toBe(defined(over).handle);
    const tab = element({ ticketDropProject: 'local' }),
      label = element({}, tab);
    const files = { ...dragEvent('dragenter', label), dataTransfer: { types: ['Files'], dropEffect: 'none' } };
    defined(enter).handle(files as never, tab as never);
    expect(files.preventDefault).toHaveBeenCalledOnce();
    expect(files.dataTransfer.dropEffect).toBe('copy');
    // A ticket drag or a drag without files is left to the ticket-copy handler.
    const text = { ...dragEvent('dragenter', label), dataTransfer: { types: ['text/plain'], dropEffect: 'none' } };
    defined(enter).handle(text as never, tab as never);
    expect(text.preventDefault).not.toHaveBeenCalled();
  });

  it('accepts a move into another column on the enter alone, the move WebKit sends onto a child', () => {
    const column = element({ ticketDropStatus: 'started', ticketDropKey: 'column:started' }),
      label = element({}, column);
    const [enter] = handlers('dragenter', STATUS_TARGETS);
    // No drag in progress: the enter is not accepted.
    const idle = dragEvent('dragenter', label);
    defined(enter).handle(idle as never, column as never);
    expect(idle.preventDefault).not.toHaveBeenCalled();
    expect(ticketDropTarget.value).toBeUndefined();

    dependencies.draggedTickets = { keys: ['git:a'], source };
    const crossing = dragEvent('dragenter', label);
    defined(enter).handle(crossing as never, column as never);
    expect(crossing.preventDefault).toHaveBeenCalledOnce();
    expect(crossing.dataTransfer.dropEffect).toBe('move');
    expect(ticketDropTarget.value).toBe('column:started');
    // The next dragover keeps the same answer.
    const over = dragEvent('dragover', label);
    defined(handlers('dragover', STATUS_TARGETS)[0]).handle(over as never, column as never);
    expect(over.preventDefault).toHaveBeenCalledOnce();
    expect(ticketDropTarget.value).toBe('column:started');
  });

  it('accepts entering the ungroup zone only for a grouped ticket outside every group', () => {
    const zone = element({ ticketDropUngroup: 'true' }),
      [enter] = handlers('dragenter', UNGROUP_TARGET);
    dependencies.draggedTickets = { keys: ['git:a'], source };
    const entering = dragEvent('dragenter', zone);
    defined(enter).handle(entering as never, zone as never);
    expect(entering.preventDefault).toHaveBeenCalledOnce();
    expect(entering.dataTransfer.dropEffect).toBe('move');
    // Over a group inside the zone, the group takes the drop instead.
    const group = element({ ticketDropGroup: 'G2' }, zone),
      overGroup = dragEvent('dragenter', group);
    defined(enter).handle(overGroup as never, zone as never);
    expect(overGroup.preventDefault).not.toHaveBeenCalled();
  });
});

describe('HS2-Z5Y2DS drops on the merged Completed column', () => {
  let dependencies: ShellAndGlobalInteractionsDependencies;
  let execute: ReturnType<typeof vi.fn>, bulk: ReturnType<typeof vi.fn>, setGroup: ReturnType<typeof vi.fn>;
  beforeEach(() => {
    registrations.length = 0;
    ticketDropTarget.value = undefined;
    vi.stubGlobal('window', { addEventListener: vi.fn(), matchMedia: () => ({ matches: false }) });
    vi.stubGlobal('document', { body: {}, addEventListener: vi.fn() });
    execute = vi.fn();
    bulk = vi.fn();
    setGroup = vi.fn();
    const known: Record<string, unknown> = {
      draggedTickets: undefined,
      project: () => source,
      projects: signal([source]),
      tickets: signal([
        { slug: 'HS2-V', qualified_id: 'git:v', status: 'verified', group: 'G1' },
        { slug: 'HS2-C', qualified_id: 'git:c', status: 'completed', group: 'G1' },
        { slug: 'HS2-S', qualified_id: 'git:s', status: 'started' },
      ]),
      selectedTicketKeys: signal([]),
      ticketGroups: { disabledReason: () => undefined, setGroup },
      history: () => ({ execute }),
      executeBulkTicketAction: bulk,
    };
    dependencies = new Proxy(known, {
      get: (target, key: string) => (key in target ? target[key] : Object.assign(vi.fn(), { value: undefined })),
      set: (target, key: string, value) => {
        target[key] = value;
        return true;
      },
    }) as unknown as ShellAndGlobalInteractionsDependencies;
    wireShellAndGlobalInteractions(dependencies);
  });
  afterEach(() => vi.unstubAllGlobals());

  /** The merged column and a group inside it, with `closest` resolving both selectors. */
  function mergedColumn() {
    const column: FakeElement = {
      dataset: { ticketDropStatus: 'completed', ticketColumnStatuses: 'completed verified' },
      closest: (selector) =>
        selector.includes('ticket-board-column') || selector.includes('drop-status') ? column : null,
      matches: () => false,
      contains: () => true,
    };
    const group: FakeElement = {
      dataset: { ticketDropGroup: '', ticketGroup: 'G2', ticketGroupScope: 'completed' },
      parent: column,
      closest: (selector) =>
        selector.includes('ticket-drop-group') ? group : selector.includes('ticket-board-column') ? column : null,
      matches: () => false,
      contains: () => true,
    };
    return { column, group };
  }
  const drop = (target: FakeElement) => ({ ...dragEvent('drop', target), stopPropagation: vi.fn() });

  it('lets a group in the merged column take a verified ticket, and a started one not', () => {
    const { group } = mergedColumn(),
      [enter] = handlers('dragenter', '[data-ticket-drop-group]');
    dependencies.draggedTickets = { keys: ['git:v'], source };
    const verified = dragEvent('dragenter', group);
    defined(enter).handle(verified as never, group as never);
    expect(verified.preventDefault).toHaveBeenCalledOnce();
    dependencies.draggedTickets = { keys: ['git:s'], source };
    const started = dragEvent('dragenter', group);
    defined(enter).handle(started as never, group as never);
    expect(started.preventDefault).not.toHaveBeenCalled();
  });

  it('joins the group without a status for a verified ticket dropped on a group in its own column', () => {
    const { column, group } = mergedColumn(),
      [onColumn] = handlers('drop', '[data-ticket-drop-status]');
    dependencies.draggedTickets = { keys: ['git:v'], source };
    defined(onColumn).handle(drop(group) as never, column as never);
    expect(setGroup).toHaveBeenCalledWith(['git:v'], 'G2');
    expect(execute).not.toHaveBeenCalled();
    expect(bulk).not.toHaveBeenCalled();
  });

  it('never rewrites verified or completed tickets, or a whole group, dropped on their own merged column', () => {
    const { column } = mergedColumn(),
      [onColumn] = handlers('drop', '[data-ticket-drop-status]');
    for (const draggedTickets of [
      { keys: ['git:v'], source },
      { keys: ['git:v', 'git:c'], source, wholeGroup: true },
    ]) {
      dependencies.draggedTickets = draggedTickets;
      defined(onColumn).handle(drop(column) as never, column as never);
    }
    expect(execute).not.toHaveBeenCalled();
    expect(bulk).not.toHaveBeenCalled();
    // A ticket from another column still takes the column's status.
    dependencies.draggedTickets = { keys: ['git:s'], source };
    defined(onColumn).handle(drop(column) as never, column as never);
    expect(execute).toHaveBeenCalledWith('git:s', { status: 'completed' });
  });
});
