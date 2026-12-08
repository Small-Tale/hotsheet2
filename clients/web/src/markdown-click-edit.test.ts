import { describe, expect, it } from 'vitest';

import {
  clickBeginsMarkdownEdit,
  clickCompletingShiftedPress,
  firstPressOf,
  hasTextSelectionWithin,
  keyBeginsMarkdownEdit,
  MARKDOWN_INTERACTIVE_SELECTOR,
  pressOnEditSurface,
  repeatPressOfOpenedEditor,
  repeatPressWouldLeaveNewEditor,
  startsInInteractiveDescendant,
} from './markdown-click-edit';

/** A minimal element tree: `interactive` stands in for a selector match, as the browser decides it. */
interface FakeElement {
  localName: string;
  interactive: boolean;
  parentElement: FakeElement | null;
  matches(selector: string): boolean;
  contains(other: unknown): boolean;
}
function element(localName: string, parent: FakeElement | null = null, interactive = false): FakeElement {
  const node: FakeElement = {
    localName,
    interactive,
    parentElement: parent,
    matches: (selector) => selector === MARKDOWN_INTERACTIVE_SELECTOR && node.interactive,
    contains(other) {
      for (let current = other as FakeElement | null; current; current = current.parentElement)
        if (current === node) return true;
      return false;
    },
  };
  return node;
}
function tree() {
  const surface = element('div', null, true),
    paragraph = element('p', surface),
    text = element('strong', paragraph),
    link = element('a', paragraph, true),
    linkLabel = element('code', link),
    awButton = element('wa-button', surface),
    outside = element('span');
  return { surface, paragraph, text, link, linkLabel, awButton, outside };
}
const click = (target: unknown, overrides: Partial<MouseEvent> = {}) =>
  ({
    defaultPrevented: false,
    button: 0,
    metaKey: false,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    target,
    ...overrides,
  }) as MouseEvent;
const noSelection = { isCollapsed: true, rangeCount: 0, getRangeAt: () => ({}) as Range };

describe('single-click Markdown edit entry (HS2-H1K9YY)', () => {
  it('lists links, buttons, enabled form controls, and role/action controls as interactive', () => {
    for (const fragment of [
      'a[href]',
      'button',
      'input:not(:disabled)',
      '[data-action]',
      '[role="button"]',
      '[role="link"]',
      'summary',
    ])
      expect(MARKDOWN_INTERACTIVE_SELECTOR.split(',')).toContain(fragment);
    // A rendered GFM task checkbox is disabled, so clicking it is ordinary content, not a control.
    expect(MARKDOWN_INTERACTIVE_SELECTOR).not.toMatch(/(^|,)input(,|$)/);
  });

  it('treats plain content as editable and links, their children, and Web Awesome hosts as their own action', () => {
    const { surface, paragraph, text, link, linkLabel, awButton, outside } = tree();
    expect(startsInInteractiveDescendant(text, surface)).toBe(false);
    expect(startsInInteractiveDescendant(paragraph, surface)).toBe(false);
    // The surface itself is a role=button; only descendants count, so a click on its padding edits.
    expect(startsInInteractiveDescendant(surface, surface)).toBe(false);
    expect(startsInInteractiveDescendant(link, surface)).toBe(true);
    expect(startsInInteractiveDescendant(linkLabel, surface)).toBe(true);
    expect(startsInInteractiveDescendant(awButton, surface)).toBe(true);
    expect(startsInInteractiveDescendant(outside, surface)).toBe(false);
    expect(startsInInteractiveDescendant(null, surface)).toBe(false);
    expect(startsInInteractiveDescendant({}, surface)).toBe(false);
  });

  it('begins editing only for a plain primary click on content', () => {
    const { surface, text, link } = tree();
    const begins = (event: MouseEvent) => {
      const original = globalThis.getSelection;
      globalThis.getSelection = () => noSelection as unknown as Selection;
      try {
        return clickBeginsMarkdownEdit(event, surface);
      } finally {
        globalThis.getSelection = original;
      }
    };
    expect(begins(click(text))).toBe(true);
    expect(begins(click(link))).toBe(false);
    expect(begins(click(text, { button: 1 }))).toBe(false);
    expect(begins(click(text, { defaultPrevented: true }))).toBe(false);
    for (const modifier of ['metaKey', 'ctrlKey', 'shiftKey', 'altKey'] as const)
      expect(begins(click(text, { [modifier]: true }))).toBe(false);
  });

  it('leaves a drag-selection inside the surface alone but ignores selections elsewhere', () => {
    const { surface, text, outside } = tree();
    const selectionIn = (node: unknown) => ({
      isCollapsed: false,
      rangeCount: 1,
      getRangeAt: () => ({ commonAncestorContainer: node }) as unknown as Range,
    });
    expect(hasTextSelectionWithin(surface, selectionIn(text))).toBe(true);
    expect(hasTextSelectionWithin(surface, selectionIn(outside))).toBe(false);
    expect(hasTextSelectionWithin(surface, noSelection)).toBe(false);
    expect(hasTextSelectionWithin(surface, { ...selectionIn(text), rangeCount: 0 })).toBe(false);
    expect(hasTextSelectionWithin(surface, null)).toBe(false);
  });

  it('enters editing from Enter or Space on the surface but leaves keys on nested links to them', () => {
    const { surface, link } = tree();
    const key = (keyName: string, target: unknown, defaultPrevented = false) =>
      ({ key: keyName, target, defaultPrevented }) as KeyboardEvent;
    expect(keyBeginsMarkdownEdit(key('Enter', surface), surface)).toBe(true);
    expect(keyBeginsMarkdownEdit(key(' ', surface), surface)).toBe(true);
    expect(keyBeginsMarkdownEdit(key('a', surface), surface)).toBe(false);
    expect(keyBeginsMarkdownEdit(key('Enter', surface, true), surface)).toBe(false);
    expect(keyBeginsMarkdownEdit(key('Enter', link), surface)).toBe(false);
  });

  it('keeps focus in a just-opened editor on the repeat press of a double-click in the same card', () => {
    const { surface: card, paragraph, link, outside } = tree();
    const textarea = element('textarea', card, true);
    const withClosest = <T extends FakeElement>(node: T) =>
      Object.assign(node, {
        closest: (selector: string) => (selector.includes('note-card') ? card : null),
      });
    const press = (target: unknown, detail = 2, button = 0) => ({ detail, button, target }) as MouseEvent;
    expect(repeatPressWouldLeaveNewEditor(press(withClosest(paragraph)), textarea as unknown as Element)).toBe(true);
    // A press on the note's Kerf ContentItem frame padding still belongs to the note (HS2-GZDKM7).
    const selectors: string[] = [];
    const frame = Object.assign(element('div', card), {
      closest: (selector: string) => (selectors.push(selector), card),
    });
    expect(repeatPressWouldLeaveNewEditor(press(frame), textarea as unknown as Element)).toBe(true);
    expect(selectors[0]).toContain('[data-component="content-item"]:has(> [data-component="note-card"])');
    // A first press, a non-primary press, a press on the editor itself, or on a nested control is left alone.
    expect(repeatPressWouldLeaveNewEditor(press(withClosest(paragraph), 1), textarea as unknown as Element)).toBe(
      false,
    );
    expect(repeatPressWouldLeaveNewEditor(press(withClosest(paragraph), 2, 2), textarea as unknown as Element)).toBe(
      false,
    );
    expect(repeatPressWouldLeaveNewEditor(press(withClosest(textarea)), textarea as unknown as Element)).toBe(false);
    expect(repeatPressWouldLeaveNewEditor(press(withClosest(link)), textarea as unknown as Element)).toBe(false);
    // Focus elsewhere, or a press outside any click-edit container, is ordinary.
    expect(repeatPressWouldLeaveNewEditor(press(withClosest(paragraph)), { localName: 'input' })).toBe(false);
    expect(repeatPressWouldLeaveNewEditor(press(withClosest(paragraph)), null)).toBe(false);
    const stray = Object.assign(outside, { closest: () => null });
    expect(repeatPressWouldLeaveNewEditor(press(stray), textarea as unknown as Element)).toBe(false);
    expect(repeatPressWouldLeaveNewEditor(press(null), textarea as unknown as Element)).toBe(false);
  });
});

describe('the repeat press of a double-click that opened an editor (HS2-JFWZPR)', () => {
  const press = (detail: number, clientX = 100, clientY = 200, button = 0) =>
    ({ detail, button, clientX, clientY }) as MouseEvent;
  const selectors: string[] = [];
  const editor = (inContainer = true, localName = 'textarea') => ({
    localName,
    closest: (selector: string) => (selectors.push(selector), inContainer ? {} : null),
  });
  const blockedReason = editor();

  it('records only a primary first press, with the focus it found', () => {
    expect(firstPressOf(press(1), blockedReason)).toEqual({ x: 100, y: 200, active: blockedReason });
    expect(firstPressOf(press(2), blockedReason)).toBeUndefined();
    expect(firstPressOf(press(1, 100, 200, 2), blockedReason)).toBeUndefined();
  });

  it('keeps a repeat press near the first one in the editor that first click opened, wherever it lands', () => {
    const first = firstPressOf(press(1), blockedReason),
      opened = editor();
    expect(repeatPressOfOpenedEditor(press(2), first, opened as unknown as Element)).toBe(true);
    expect(selectors.at(-1)).toContain('[data-component="note-card"]');
    // Within the click slop in either direction; a third press of a triple-click too.
    expect(repeatPressOfOpenedEditor(press(2, 104, 196), first, opened as unknown as Element)).toBe(true);
    expect(repeatPressOfOpenedEditor(press(3), first, opened as unknown as Element)).toBe(true);
  });

  it('leaves every other press alone', () => {
    const first = firstPressOf(press(1), blockedReason),
      opened = editor();
    // No recorded first press, a first press, or a non-primary press.
    expect(repeatPressOfOpenedEditor(press(2), undefined, opened as unknown as Element)).toBe(false);
    expect(repeatPressOfOpenedEditor(press(1), first, opened as unknown as Element)).toBe(false);
    expect(repeatPressOfOpenedEditor(press(2, 100, 200, 2), first, opened as unknown as Element)).toBe(false);
    // The pointer moved beyond the click slop.
    expect(repeatPressOfOpenedEditor(press(2, 105, 200), first, opened as unknown as Element)).toBe(false);
    expect(repeatPressOfOpenedEditor(press(2, 100, 195), first, opened as unknown as Element)).toBe(false);
    // The first click opened nothing: focus is where it was, or not in a textarea at all.
    expect(repeatPressOfOpenedEditor(press(2), first, blockedReason as unknown as Element)).toBe(false);
    expect(repeatPressOfOpenedEditor(press(2), first, editor(true, 'input') as unknown as Element)).toBe(false);
    expect(repeatPressOfOpenedEditor(press(2), first, null)).toBe(false);
    expect(repeatPressOfOpenedEditor(press(2), first, { localName: 'textarea' })).toBe(false);
    // A repeat press that lands on the new editor keeps its caret placement and word selection.
    const onEditor = { detail: 2, button: 0, clientX: 100, clientY: 200, target: opened } as unknown as MouseEvent;
    expect(repeatPressOfOpenedEditor(onEditor, first, opened as unknown as Element)).toBe(false);
    // A textarea outside every click-to-edit container is another control's.
    expect(repeatPressOfOpenedEditor(press(2), first, editor(false) as unknown as Element)).toBe(false);
  });
});

describe('a click whose release a re-flow moved off the pressed surface (HS2-628K80)', () => {
  const SELECTOR = '[data-edit-on-click="true"]';
  function shiftedTree() {
    const { surface, paragraph, text, link, outside } = tree();
    const list = element('div');
    surface.parentElement = list;
    const sibling = element('p', list);
    const closest = (node: FakeElement) =>
      Object.assign(node, {
        isConnected: true,
        closest: (selector: string) => {
          if (selector !== SELECTOR) return null;
          for (let current: FakeElement | null = node; current; current = current.parentElement)
            if (current === surface) return surface;
          return null;
        },
      });
    for (const node of [surface, paragraph, text, link, outside, list, sibling]) closest(node);
    return { surface, paragraph, text, link, outside, list, sibling };
  }
  const mouse = (target: unknown, x = 10, y = 20, overrides: Partial<MouseEvent> = {}) =>
    Object.assign(click(target, overrides), { clientX: x, clientY: y });
  const collapsed = { isCollapsed: true };

  it('records a primary press on plain surface content only', () => {
    const { surface, text, link, outside } = shiftedTree();
    expect(pressOnEditSurface(mouse(text), SELECTOR)).toEqual({ surface, x: 10, y: 20 });
    expect(pressOnEditSurface(mouse(surface), SELECTOR)?.surface).toBe(surface);
    // A nested link, a non-primary button, or a press outside any surface records nothing.
    expect(pressOnEditSurface(mouse(link), SELECTOR)).toBeUndefined();
    expect(pressOnEditSurface(mouse(text, 10, 20, { button: 2 }), SELECTOR)).toBeUndefined();
    expect(pressOnEditSurface(mouse(outside), SELECTOR)).toBeUndefined();
    expect(pressOnEditSurface(mouse(null), SELECTOR)).toBeUndefined();
    expect(pressOnEditSurface(mouse({}), SELECTOR)).toBeUndefined();
  });

  it('completes the press when the click was retargeted to an ancestor at the press point', () => {
    const { surface, text, list } = shiftedTree();
    const press = pressOnEditSurface(mouse(text), SELECTOR);
    expect(clickCompletingShiftedPress(mouse(list), press, collapsed)).toBe(surface);
    // Within the slop a still pointer counts; no selection API (null) is no selection.
    expect(clickCompletingShiftedPress(mouse(list, 14, 16), press, null)).toBe(surface);
  });

  it('leaves ordinary clicks, drags, selections, modified clicks, and detached surfaces alone', () => {
    const { surface, text, list, sibling } = shiftedTree();
    const press = pressOnEditSurface(mouse(text), SELECTOR)!;
    // Inside the surface the ordinary delegated path handles the click, so it never begins twice.
    expect(clickCompletingShiftedPress(mouse(text), press, collapsed)).toBeUndefined();
    expect(clickCompletingShiftedPress(mouse(surface), press, collapsed)).toBeUndefined();
    // A target that does not contain the surface was not a re-flowed release.
    expect(clickCompletingShiftedPress(mouse(sibling), press, collapsed)).toBeUndefined();
    expect(clickCompletingShiftedPress(mouse(null), press, collapsed)).toBeUndefined();
    expect(clickCompletingShiftedPress(mouse({}), press, collapsed)).toBeUndefined();
    // The pointer moved: a drag, not a click.
    expect(clickCompletingShiftedPress(mouse(list, 15, 20), press, collapsed)).toBeUndefined();
    expect(clickCompletingShiftedPress(mouse(list, 10, 25), press, collapsed)).toBeUndefined();
    expect(clickCompletingShiftedPress(mouse(list), press, { isCollapsed: false })).toBeUndefined();
    expect(clickCompletingShiftedPress(mouse(list, 10, 20, { button: 1 }), press, collapsed)).toBeUndefined();
    expect(
      clickCompletingShiftedPress(mouse(list, 10, 20, { defaultPrevented: true }), press, collapsed),
    ).toBeUndefined();
    for (const modifier of ['metaKey', 'ctrlKey', 'shiftKey', 'altKey'] as const)
      expect(clickCompletingShiftedPress(mouse(list, 10, 20, { [modifier]: true }), press, collapsed)).toBeUndefined();
    expect(clickCompletingShiftedPress(mouse(list), undefined, collapsed)).toBeUndefined();
    expect(
      clickCompletingShiftedPress(mouse(list), { ...press, surface: { ...surface, isConnected: false } }, collapsed),
    ).toBeUndefined();
  });
});
