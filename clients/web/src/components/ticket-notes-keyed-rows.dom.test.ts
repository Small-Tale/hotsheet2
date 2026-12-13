import { mount, signal } from 'kerfjs';
import { html } from 'kerfjs/html';
import { afterEach, expect, it, vi } from 'vitest';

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
  const editor = before[1].querySelector<HTMLTextAreaElement>('textarea[name="note-body"]')!;
  expect(editor.value).toBe('A local draft');
  editor.focus();
  editor.value = 'A longer local draft';
  editor.setSelectionRange(8, 8);
  draft.value = editor.value;
  conflict.value = 'Draft merge';
  const card = root.querySelector('[data-conflict-field="note:two"]');
  expect(before[1].nextElementSibling).toBe(card);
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
  expect(before[1].nextElementSibling).toBe(before[2]);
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
