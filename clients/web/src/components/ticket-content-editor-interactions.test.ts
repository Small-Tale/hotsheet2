import { describe, expect, it, vi } from 'vitest';

import { defined } from '../test-defined';
import { wireMarkdownDetailsEditor, wireNoteComposer, wireNoteEditor } from './ticket-content-editor-interactions';

interface Registration {
  event: string;
  selector: string;
  handle: (event: unknown, target: unknown) => unknown;
}
const registrations = vi.hoisted(() => [] as Registration[]);
interface Entry {
  click: boolean;
  key: boolean;
  repeat: boolean;
  opened: boolean;
  firsts: unknown[];
  press?: unknown;
  shifted?: unknown;
  presses: unknown[];
}
const entry = vi.hoisted((): Entry => ({
  click: true,
  key: true,
  repeat: false,
  opened: false,
  firsts: [],
  presses: [],
}));
vi.mock('kerfjs', async (original) => ({
  ...(await original<typeof import('kerfjs')>()),
  delegate: (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    registrations.push({ event, selector, handle });
    return () => undefined;
  },
  delegateCapture: (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    registrations.push({ event: `capture:${event}`, selector, handle });
    return () => undefined;
  },
}));
vi.mock('../markdown-click-edit', () => ({
  clickBeginsMarkdownEdit: () => entry.click,
  keyBeginsMarkdownEdit: () => entry.key,
  repeatPressWouldLeaveNewEditor: () => entry.repeat,
  firstPressOf: (event: { detail: number }) => (entry.firsts.push(event), { first: event }),
  repeatPressOfOpenedEditor: () => entry.opened,
  pressOnEditSurface: () => entry.press,
  clickCompletingShiftedPress: (_event: unknown, press: unknown) => {
    entry.presses.push(press);
    return entry.shifted;
  },
}));
const handler = (event: string, selector: string) =>
  [...registrations].reverse().find((item) => item.event === event && item.selector.includes(selector))!.handle;
const cancelable = (extra: Record<string, unknown> = {}) => ({ preventDefault: vi.fn(), ...extra });

describe('ticket content editor wiring (HS2-KM3DNM)', () => {
  it('routes the note composer open, draft, cancel, and submit', () => {
    const bindings = { open: vi.fn(), setDraft: vi.fn(), cancel: vi.fn(), submit: vi.fn() };
    wireNoteComposer({} as HTMLElement, bindings);
    const button = { id: 'button' },
      field = { value: 'Draft' },
      cancel = { id: 'cancel' },
      form = { id: 'form' };
    handler('click', 'add-ticket-note')({}, button);
    handler('input', 'new-note-body')({}, field);
    handler('click', 'cancel-new-note')({}, cancel);
    const submit = cancelable();
    handler('submit', 'create-note-form')(submit, form);
    // Every gesture names its composer element so a linked reader frame owns its own composer (HS2-ANRXAE).
    expect(bindings.open).toHaveBeenCalledWith(button);
    expect(bindings.setDraft).toHaveBeenCalledWith('Draft', field);
    expect(bindings.cancel).toHaveBeenCalledWith(cancel);
    expect(submit.preventDefault).toHaveBeenCalled();
    expect(bindings.submit).toHaveBeenCalledWith(form);
  });

  it('finishes a note composer only when focus leaves the composer', () => {
    vi.stubGlobal('Node', function Node() {});
    const finish = vi.fn();
    wireNoteComposer({} as HTMLElement, { open: vi.fn(), setDraft: vi.fn(), cancel: vi.fn(), submit: vi.fn(), finish });
    const inside = new (globalThis as unknown as { Node: new () => object }).Node(),
      outside = new (globalThis as unknown as { Node: new () => object }).Node(),
      field = { closest: () => ({ contains: (node: unknown) => node === inside }) };
    handler('focusout', 'new-note-body')({ relatedTarget: inside }, field);
    handler('focusout', 'new-note-body')({ relatedTarget: outside }, field);
    expect(finish).toHaveBeenCalledExactlyOnceWith(field);
    vi.unstubAllGlobals();
  });

  it('keeps an unsent note as a draft when focus moves to Minimize (HS2-Q8WF64)', () => {
    vi.stubGlobal('Node', function Node() {});
    const finish = vi.fn();
    wireNoteComposer({} as HTMLElement, { open: vi.fn(), setDraft: vi.fn(), cancel: vi.fn(), submit: vi.fn(), finish });
    const NodeType = (globalThis as unknown as { Node: new () => object }).Node,
      minimize = Object.assign(new NodeType(), {
        closest: (selector: string) => (selector === '[data-action="minimize-ticket-reader"]' ? {} : null),
      }),
      elsewhere = Object.assign(new NodeType(), { closest: () => null }),
      field = { closest: () => ({ contains: () => false }) };
    handler('focusout', 'new-note-body')({ relatedTarget: minimize }, field);
    expect(finish).not.toHaveBeenCalled();
    handler('focusout', 'new-note-body')({ relatedTarget: elsewhere }, field);
    expect(finish).toHaveBeenCalledExactlyOnceWith(field);
    vi.unstubAllGlobals();
  });

  it('begins note edits only when the click or key qualifies and the note has an id', () => {
    const bindings = { begin: vi.fn(), beginPrompt: vi.fn(), input: vi.fn(), finish: vi.fn(), save: vi.fn() };
    wireNoteEditor({} as HTMLElement, bindings);
    const body = { closest: () => ({ dataset: { noteId: 'n1' } }) },
      orphan = { closest: () => null };
    handler('click', 'data-edit-on-click')({}, body);
    handler('click', 'data-edit-on-click')({}, orphan);
    entry.click = false;
    handler('click', 'data-edit-on-click')({}, body);
    entry.click = true;
    const key = cancelable();
    handler('keydown', 'data-edit-on-click')(key, body);
    entry.key = false;
    const ignored = cancelable();
    handler('keydown', 'data-edit-on-click')(ignored, body);
    entry.key = true;
    expect(bindings.begin.mock.calls).toEqual([
      ['n1', body],
      ['n1', body],
    ]);
    expect(key.preventDefault).toHaveBeenCalled();
    expect(ignored.preventDefault).not.toHaveBeenCalled();
  });

  it('opens a FEEDBACK NEEDED prompt only from its Edit Note action or a body double-click (HS2-ZXGEFE)', () => {
    const bindings = { begin: vi.fn(), beginPrompt: vi.fn(), input: vi.fn(), finish: vi.fn(), save: vi.fn() };
    wireNoteEditor({} as HTMLElement, bindings);
    const button = { closest: () => ({ dataset: { noteId: 'p1' } }) },
      body = { closest: () => ({ dataset: { noteId: 'p1' } }) },
      orphan = { closest: () => null },
      onLink = { target: { closest: (selector: string) => (selector.includes('a') ? {} : null) } },
      onText = { target: { closest: () => null } };
    handler('click', 'edit-feedback-prompt')({}, button);
    handler('click', 'edit-feedback-prompt')({}, orphan);
    handler('dblclick', 'data-feedback-prompt-body')(onText, body);
    // A double-click on a link inside the prompt keeps the link's own action.
    handler('dblclick', 'data-feedback-prompt-body')(onLink, body);
    // HS2-08EAH1: a double-click on a sidebar choice option is two toggles, never Edit Note.
    const onChoice = { target: { closest: (selector: string) => (selector.includes('[data-choice-id]') ? {} : null) } };
    handler('dblclick', 'data-feedback-prompt-body')(onChoice, body);
    // HS2-JFWZPR: the repeat press of a double-click that opened another editor opens no prompt.
    handler('dblclick', 'data-feedback-prompt-body')({ ...onText, defaultPrevented: true }, body);
    expect(bindings.beginPrompt.mock.calls).toEqual([
      ['p1', button],
      ['p1', body],
    ]);
    expect(bindings.begin).not.toHaveBeenCalled();
  });

  it('drafts notes and replies, finishes only note edits on focus-leave, and saves', async () => {
    const bindings = { begin: vi.fn(), beginPrompt: vi.fn(), input: vi.fn(), finish: vi.fn(), save: vi.fn() };
    wireNoteEditor({} as HTMLElement, bindings);
    const page = { activeElement: null, querySelectorAll: () => [] },
      edit = { dataset: { noteId: 'n1' }, isConnected: true, ownerDocument: page },
      reply = { dataset: { noteId: 'n2', noteResponse: 'true' }, isConnected: true };
    handler('input', 'note-body')({}, edit);
    handler('input', 'note-body')({}, reply);
    handler('focusout', 'note-body')({}, edit);
    handler('focusout', 'note-body')({}, reply);
    handler('click', 'save-note-edit')({}, reply);
    await Promise.resolve();
    expect(bindings.input.mock.calls).toEqual([
      [edit, 'n1', false],
      [reply, 'n2', true],
    ]);
    expect(bindings.finish.mock.calls).toEqual([[edit]]);
    expect(bindings.save).toHaveBeenCalledWith(reply);
  });

  it('keeps a note edit open when a layout redraw removed its focused field and drew the edit again (HS2-H9ZB5N)', async () => {
    const bindings = { begin: vi.fn(), beginPrompt: vi.fn(), input: vi.fn(), finish: vi.fn(), save: vi.fn() };
    wireNoteEditor({} as HTMLElement, bindings);
    const field = (noteId: string, noteResponse?: string) => ({
      dataset: { noteId, ...(noteResponse ? { noteResponse } : {}) },
      getAttribute: (name: string) => (name === 'name' ? 'note-body' : null),
    });
    // The page now holds n1's redrawn edit, n2's reply editor (no n2 edit), and n3's redrawn edit.
    const redrawnN1 = field('n1'),
      redrawnN3 = field('n3'),
      page = { activeElement: null as unknown, querySelectorAll: vi.fn(() => [redrawnN1, field('n2', 'true')]) },
      leaving = (noteId: string, isConnected: boolean) => ({ ...field(noteId), isConnected, ownerDocument: page });
    // Chromium reports a redraw removing the focused field as a focus leave; n1's edit was drawn again.
    handler('focusout', 'note-body')({}, leaving('n1', false));
    // A removed field whose edit was not drawn again (the edit closed) still finishes.
    const closed = leaving('n2', false);
    handler('focusout', 'note-body')({}, closed);
    await Promise.resolve();
    expect(bindings.finish.mock.calls).toEqual([[closed]]);
    // The wide reader dialog takes focus into n3's redrawn edit while the old field is still drawn.
    page.activeElement = redrawnN3;
    handler('focusout', 'note-body')({}, leaving('n3', true));
    await Promise.resolve();
    // Focus leaving a connected edit for anything else finishes it.
    page.activeElement = { getAttribute: () => null, dataset: {} };
    const left = leaving('n1', true);
    handler('focusout', 'note-body')({}, left);
    await Promise.resolve();
    expect(bindings.finish.mock.calls).toEqual([[closed], [left]]);
  });

  it('enters, drafts, and leaves the Markdown editor, distinguishing moves inside the editor', () => {
    vi.stubGlobal('document', { activeElement: null });
    vi.stubGlobal('Node', function Node() {});
    const bindings = { begin: vi.fn(), input: vi.fn(), focusLeave: vi.fn(), toggleExpanded: vi.fn() };
    wireMarkdownDetailsEditor({} as HTMLElement, bindings);
    const press = cancelable();
    handler('capture:mousedown', '*')(press, {});
    entry.repeat = true;
    handler('capture:mousedown', '*')(press, {});
    entry.repeat = false;
    expect(press.preventDefault).toHaveBeenCalledTimes(1);
    const preview = {};
    handler('click', 'edit-markdown')({}, preview);
    handler('keydown', 'edit-markdown')(cancelable(), preview);
    expect(bindings.begin.mock.calls).toEqual([[preview], [preview]]);
    const field = {
      closest: () => ({ contains: (node: unknown) => node === inside }),
    };
    const inside = new (globalThis as unknown as { Node: new () => object }).Node(),
      outside = new (globalThis as unknown as { Node: new () => object }).Node();
    handler('input', 'markdown-source')({}, field);
    handler('focusout', 'markdown-source')({ relatedTarget: inside }, field);
    handler('focusout', 'markdown-source')({ relatedTarget: outside }, field);
    handler('focusout', 'markdown-source')({ relatedTarget: null }, field);
    const toggle = cancelable();
    handler('mousedown', 'toggle-markdown-expanded')(toggle, {});
    // WebKit never focuses a pressed button: the press keeps the source focused (HS2-628K80).
    expect(toggle.preventDefault).toHaveBeenCalledTimes(1);
    handler('click', 'toggle-markdown-expanded')({}, {});
    expect(bindings.input).toHaveBeenCalledWith(field);
    expect(bindings.focusLeave.mock.calls).toEqual([
      [field, inside, true],
      [field, outside, false],
      [field, null, false],
    ]);
    expect(bindings.toggleExpanded).toHaveBeenCalledTimes(1);
    vi.unstubAllGlobals();
  });

  it('completes a press whose click a re-flow retargeted, for notes and Details (HS2-628K80)', () => {
    const note = { begin: vi.fn(), beginPrompt: vi.fn(), input: vi.fn(), finish: vi.fn(), save: vi.fn() };
    wireNoteEditor({} as HTMLElement, note);
    const noteBody = { closest: () => ({ dataset: { noteId: 'n1' } }) },
      pressNote = handler('capture:mousedown', '*'),
      clickNote = handler('click', '*');
    entry.presses.length = 0;
    // The click consumes the recorded press, so a later click never reuses it.
    entry.press = { surface: noteBody };
    pressNote({}, {});
    entry.shifted = noteBody;
    clickNote({}, {});
    entry.shifted = undefined;
    clickNote({}, {});
    expect(entry.presses).toEqual([{ surface: noteBody }, undefined]);
    expect(note.begin.mock.calls).toEqual([['n1', noteBody]]);

    const details = { begin: vi.fn(), input: vi.fn(), focusLeave: vi.fn() },
      before = registrations.length;
    wireMarkdownDetailsEditor({} as HTMLElement, details);
    const [pressDetails, clickDetails] = registrations.slice(before, before + 2).map((item) => item.handle),
      preview = { id: 'preview' };
    entry.press = { surface: preview };
    defined(pressDetails)({}, {});
    entry.shifted = preview;
    defined(clickDetails)({}, {});
    entry.shifted = undefined;
    entry.press = undefined;
    expect(details.begin).toHaveBeenCalledExactlyOnceWith(preview);
  });

  it('keeps every event of a double-click repeat press in the editor its first click opened (HS2-JFWZPR)', () => {
    vi.stubGlobal('document', { activeElement: null });
    wireMarkdownDetailsEditor({} as HTMLElement, { begin: vi.fn(), input: vi.fn(), focusLeave: vi.fn() });
    const press = handler('capture:mousedown', '*'),
      click = handler('capture:click', '*'),
      dblclick = handler('capture:dblclick', '*');
    entry.firsts.length = 0;
    // The first press is recorded; it is never itself a repeat.
    const first = cancelable({ detail: 1 });
    press(first, {});
    expect(entry.firsts).toEqual([first]);
    expect(first.preventDefault).not.toHaveBeenCalled();
    // The repeat press keeps focus, and its click and dblclick start no other edit.
    entry.opened = true;
    const repeat = cancelable({ detail: 2 }),
      repeatClick = cancelable({ detail: 2 }),
      repeatDouble = cancelable({ detail: 2 });
    press(repeat, {});
    click(repeatClick, {});
    dblclick(repeatDouble, {});
    expect(entry.firsts).toHaveLength(1);
    expect([repeat, repeatClick, repeatDouble].map((event) => event.preventDefault.mock.calls.length)).toEqual([
      1, 1, 1,
    ]);
    // A later ordinary sequence is left alone, including a stray single click.
    entry.opened = false;
    const next = cancelable({ detail: 1 }),
      nextClick = cancelable({ detail: 1 }),
      secondPress = cancelable({ detail: 2 }),
      secondClick = cancelable({ detail: 2 });
    press(next, {});
    click(nextClick, {});
    press(secondPress, {});
    click(secondClick, {});
    expect([next, nextClick, secondPress, secondClick].some((event) => event.preventDefault.mock.calls.length)).toBe(
      false,
    );
    vi.unstubAllGlobals();
  });

  it('leaves the expand toggle unwired when the host hides it', () => {
    const before = registrations.filter((item) => item.selector.includes('toggle-markdown-expanded')).length;
    wireMarkdownDetailsEditor({} as HTMLElement, { begin: vi.fn(), input: vi.fn(), focusLeave: vi.fn() });
    expect(registrations.filter((item) => item.selector.includes('toggle-markdown-expanded'))).toHaveLength(before);
  });
});
