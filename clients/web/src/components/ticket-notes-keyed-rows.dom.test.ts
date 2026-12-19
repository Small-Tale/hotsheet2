import { mount, signal } from 'kerfjs';
import { html } from 'kerfjs/html';
import { afterEach, expect, it, vi } from 'vitest';

import { defined } from '../test-defined';
import { scopedTicketNoteKey, TicketNoteWindows, wireTicketNoteWindows } from '../ticket-note-window';
import type { NoteCardProps } from './note-card';
import { TicketFieldConflict } from './ticket-field-conflict';
import { TicketNotes } from './ticket-notes';

const rendered = vi.hoisted(() => [] as string[]);
vi.mock('./markdown-preview', async (original) => {
  const actual = await original<typeof import('./markdown-preview')>();
  return {
    ...actual,
    MarkdownPreview: (props: Parameters<typeof actual.MarkdownPreview>[0]) => {
      rendered.push(props.source);
      return actual.MarkdownPreview(props);
    },
  };
});

const note = (id: string, body = `Body of ${id}`): NoteCardProps => ({
  id,
  body,
  kind: 'regular',
  author: 'Synthetic author',
  time: 'Now',
});

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
  vi.restoreAllMocks();
  document.body.replaceChildren();
  rendered.length = 0;
});

function mountNotes(render: () => ReturnType<typeof TicketNotes>) {
  const root = document.createElement('div');
  document.body.append(root);
  dispose = mount(root, render);
  return root;
}

function row(root: ParentNode, id: string) {
  const current = root.querySelector(`[data-key="note-${id}"]`);
  if (!current) throw new Error(`Missing note ${id}`);
  return current;
}

it('HS2-7G2YV1 constructs only the newest ten note cards on first open', () => {
  const notes = Array.from({ length: 63 }, (_value, index) => note(String(index + 1)));
  const noteWindow = new TicketNoteWindows().open('inspector', 'fixture:ticket');
  const root = mountNotes(() => TicketNotes({ notes, listKey: 'notes/initial-window', noteWindow }));
  const newest = notes.slice(-10);

  expect(
    [...root.querySelectorAll('.ticket-notes__list article[data-note-id]')].map((card) =>
      card.getAttribute('data-note-id'),
    ),
  ).toEqual(newest.map((item) => item.id));
  expect(rendered).toEqual(newest.map((item) => item.body));
});

it('HS2-7G2YV1 adds fifty earlier cards and the final remainder without replacing current rows', () => {
  const notes = signal(Array.from({ length: 64 }, (_value, index) => note(String(index + 1))));
  const windows = new TicketNoteWindows(),
    noteWindow = windows.open('inspector', 'fixture:ticket');
  const root = mountNotes(() => TicketNotes({ notes: notes.value, listKey: 'notes/batches', noteWindow }));
  const stop = wireTicketNoteWindows(root, windows);
  const earlier = () => root.querySelector<HTMLButtonElement>('[data-action="show-earlier-ticket-notes"]');
  const count = () => root.querySelectorAll('.ticket-notes__list article[data-note-id]').length;
  const newest = row(root, '64');
  try {
    expect(count()).toBe(10);
    expect(earlier()?.textContent.trim()).toBe('Show 50 earlier notes');
    rendered.length = 0;
    earlier()?.click();
    expect(count()).toBe(60);
    expect(rendered).toHaveLength(50);
    expect(row(root, '64')).toBe(newest);

    // A refresh can add a note and remove the oldest revealed one.
    notes.value = [...notes.value.filter(({ id }) => id !== '5'), note('65')];
    expect(count()).toBe(60);
    expect(row(root, '6')).toBeDefined();
    expect(earlier()?.textContent.trim()).toBe('Show 4 earlier notes');
    earlier()?.click();
    expect(count()).toBe(64);
    expect(row(root, '64')).toBe(newest);
    expect(earlier()).toBeNull();
  } finally {
    stop();
  }
});

it('HS2-7G2YV1 keeps a targeted grouped note and an older edit in the owning window', () => {
  const notes = [
    ...Array.from({ length: 20 }, (_value, index) => note(String(index + 1))),
    { ...note('rating'), feedbackFor: '1' },
  ];
  const windows = new TicketNoteWindows();
  windows.reveal('reader', 'fixture:ticket', 'rating');
  const noteWindow = windows.open('reader', 'fixture:ticket');
  const root = mountNotes(() =>
    TicketNotes({ notes, listKey: 'notes/targeted', noteWindow, editingNoteId: '4', noteDraft: 'Older local draft' }),
  );
  const topRows = [...root.querySelectorAll('.ticket-notes__list > [data-key]')];
  const renderedIds = topRows.map((card) => card.getAttribute('data-key')?.slice('note-'.length));
  expect(renderedIds).toEqual(['1', '4', ...notes.slice(-11, -1).map(({ id }) => id)]);
  expect(row(root, '1').querySelector('[data-note-id="rating"]')).not.toBeNull();
  expect(row(root, '4').querySelector<HTMLTextAreaElement>('textarea[name="note-body"]')?.value).toBe(
    'Older local draft',
  );
  expect(windows.open('inspector', 'fixture:ticket').data.peek().target).toBeUndefined();
  windows.move('reader', 'detached-reader', 'fixture:ticket');
  expect(windows.current('reader', 'fixture:ticket')).toBeUndefined();
  expect(windows.open('detached-reader', 'fixture:ticket').data.peek().target).toBe('rating');
  expect(windows.open('reader', 'fixture:another-ticket').data.peek().target).toBeUndefined();
  windows.close('detached-reader');
  expect(windows.current('detached-reader', 'fixture:ticket')).toBeUndefined();
});

it('HS2-VDA8XX clears inspector and reader note windows on disposal', () => {
  const notes = Array.from({ length: 63 }, (_value, index) => note(String(index + 1)));
  const inspectorTicket = scopedTicketNoteKey('local-checkout', 'SYN-1');
  const readerTicket = scopedTicketNoteKey('remote-checkout', 'SYN-1');
  const windows = new TicketNoteWindows();
  const oldInspector = windows.open('inspector', inspectorTicket);
  const oldReader = windows.open('detached-reader', readerTicket);
  windows.reveal(oldReader.scope, oldReader.ticket, '1');
  const inspector = signal(oldInspector);
  const reader = signal(oldReader);
  const root = mountNotes(
    () =>
      html`<div>
        ${TicketNotes({ notes, listKey: 'notes/inspector-reset', noteWindow: inspector.value })}
        ${TicketNotes({ notes, listKey: 'notes/reader-reset', noteWindow: reader.value })}
      </div>`,
  );
  const stop = wireTicketNoteWindows(root, windows);
  function showEarlier(scope: string) {
    const button = root.querySelector<HTMLButtonElement>(
      `[data-action="show-earlier-ticket-notes"][data-note-window-scope="${scope}"]`,
    );
    if (!button) throw new Error(`Missing earlier notes control for ${scope}`);
    return button;
  }

  try {
    showEarlier(oldInspector.scope).click();
    const previousInspectorData = oldInspector.data.peek();
    expect(previousInspectorData.revealed).toHaveLength(50);
    expect(oldReader.data.peek()).toEqual({ target: '1' });
    const staleButton = showEarlier(oldInspector.scope);

    windows.reset();
    expect(windows.current(oldInspector.scope, inspectorTicket)).toBeUndefined();
    expect(windows.current(oldReader.scope, readerTicket)).toBeUndefined();
    staleButton.click();
    expect(oldInspector.data.peek()).toBe(previousInspectorData);

    inspector.value = windows.open(oldInspector.scope, inspectorTicket);
    reader.value = windows.open(oldReader.scope, readerTicket);
    expect(inspector.value.data.peek()).toEqual({});
    expect(reader.value.data.peek()).toEqual({});
    showEarlier(inspector.value.scope).click();
    expect(inspector.value.data.peek().revealed).toHaveLength(50);
    expect(reader.value.data.peek()).toEqual({});
  } finally {
    stop();
  }
});

it('HS2-0BGD46 renders no unchanged notes and morphs an immutable refresh in place', () => {
  const unrelated = signal(0),
    notes = signal([note('one'), note('two'), note('three')]);
  const root = mountNotes(
    () =>
      html`<div>
        <span>${unrelated.value}</span>
        ${TicketNotes({ notes: notes.value.map((item) => ({ ...item })), listKey: 'notes/refresh' })}
      </div>`,
  );
  const initial = ['one', 'two', 'three'].map((id) => row(root, id));
  expect(rendered.splice(0)).toEqual(['Body of one', 'Body of two', 'Body of three']);

  unrelated.value = 1;
  expect(rendered).toEqual([]);
  expect(root.innerHTML).toContain('<!--kf-list:');

  notes.value = [note('three'), note('one'), note('two', 'Fresh text')];
  expect(rendered).toEqual(['Fresh text']);
  expect(row(root, 'two').textContent).toContain('Fresh text');
  expect([...root.querySelectorAll('.ticket-notes__list > [data-key]')]).toEqual([initial[2], initial[0], initial[1]]);
});

it('HS2-0BGD46 retains the edited row, focused caret and neighboring notes across draft and conflict changes', () => {
  // jsdom has no canvas text measurement. Keep the conflict textarea on its fallback.
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  const notes = signal([note('one'), note('two'), note('three')]),
    editing = signal<string | undefined>(undefined),
    draft = signal('A local draft'),
    conflict = signal<string | undefined>(undefined);
  const root = mountNotes(() =>
    TicketNotes({
      notes: notes.value,
      listKey: 'notes/edited',
      editingNoteId: editing.value,
      noteDraft: draft.value,
      noteConflict:
        conflict.value === undefined
          ? undefined
          : {
              noteId: 'two',
              card: TicketFieldConflict({
                conflict: {
                  key: 'note:two',
                  field: 'note',
                  label: 'Note',
                  base: 'Base',
                  mine: 'Mine',
                  theirs: 'Theirs',
                },
                resolution: conflict.value,
              }),
            },
    }),
  );
  const before = ['one', 'two', 'three'].map((id) => row(root, id));
  editing.value = 'two';
  const editor = defined(before[1]).querySelector<HTMLTextAreaElement>('textarea[name="note-body"]')!;
  expect(editor.value).toBe('A local draft');
  editor.focus();
  editor.value = 'A longer local draft';
  editor.setSelectionRange(8, 8);
  draft.value = editor.value;
  conflict.value = 'Draft merge';
  const card = root.querySelector('[data-conflict-field="note:two"]');
  expect(before[1]?.nextElementSibling).toBe(card);
  expect(card?.nextElementSibling).toBe(before[2]);
  conflict.value = 'Revised merge';
  expect(root.querySelector('[data-conflict-field="note:two"]')).toBe(card);
  expect(document.activeElement).toBe(editor);
  expect(editor.selectionStart).toBe(8);
  expect(editor.value).toBe('A longer local draft');
  expect(['one', 'two', 'three'].map((id) => row(root, id))).toEqual(before);

  conflict.value = undefined;
  editing.value = undefined;
  expect(root.querySelector('[data-conflict-field]')).toBeNull();
  expect(before[1]?.nextElementSibling).toBe(before[2]);
  expect(row(root, 'two')).toBe(before[1]);
  notes.value = [];
  expect(root.querySelector('.ticket-notes__empty')?.textContent).toBe('No notes added.');
  notes.value = [note('new')];
  expect(row(root, 'new').textContent).toContain('Body of new');
});

it('HS2-0BGD46 preserves a stable list beside another surface and refreshes resolved attachment links', () => {
  const showReader = signal(false),
    attachmentTarget = signal('HS2-SHARED');
  const root = mountNotes(() => {
    const resolved = attachmentTarget.value;
    return html`<div>
      ${showReader.value ? TicketNotes({ notes: [note('same', 'Reader body')], listKey: 'notes/reader' }) : ''}
      <div data-inspector>
        ${TicketNotes({
          notes: [note('same', '[Open file](attachment:[HS2-SHARED]report.txt)'), note('plain')],
          listKey: 'notes/inspector',
          attachmentContext: {
            checkout: 'synthetic',
            ticket: 'HS2-OWNER',
            resolveTicket: () => resolved,
          },
        })}
      </div>
    </div>`;
  });
  const inspector = root.querySelector('[data-inspector]')!;
  const linked = row(inspector, 'same');
  expect(linked.querySelector('a')?.getAttribute('href')).toContain('/tickets/HS2-SHARED/');
  rendered.length = 0;
  showReader.value = true;
  expect(root.textContent).toContain('Reader body');
  attachmentTarget.value = 'second:qualified';
  // The host resolver captures rows during the render. An unrelated refresh installs its new result.
  showReader.value = false;
  expect(row(inspector, 'same')).toBe(linked);
  expect(linked.querySelector('a')?.getAttribute('href')).toContain('/tickets/second%3Aqualified/');
  expect(rendered).not.toContain('Body of plain');
});
