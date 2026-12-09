import { signal } from 'kerfjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { allFeaturesOn, featureSettings, resetFeatureSettings } from '../feature-areas';
import type { ShortcutChord } from '../keyboard-shortcuts';
import { KeyboardSettings } from './keyboard-settings';
import { type KeyboardSettingsEvent, wireKeyboardSettings } from './keyboard-settings-interactions';

function mount(options: { apple?: boolean; overrides?: Record<string, ShortcutChord>; within?: string } = {}) {
  const overrides = signal<Record<string, ShortcutChord>>(options.overrides ?? {});
  const capturingId = signal<string | undefined>(undefined);
  const persist = vi.fn<(next: Record<string, ShortcutChord>) => void>();
  const events: KeyboardSettingsEvent[] = [];
  const root = document.createElement('div');
  const render = () => {
    root.innerHTML = String(
      KeyboardSettings({ overrides: overrides.value, capturingId: capturingId.value, apple: options.apple ?? true }),
    );
  };
  render();
  document.body.replaceChildren(root);
  const dispose = wireKeyboardSettings(root, {
    overrides,
    capturingId,
    apple: () => options.apple ?? true,
    persist,
    report: (event) => events.push(event),
    within: options.within,
  });
  return { root, overrides, capturingId, persist, events, dispose, render };
}

const click = (root: HTMLElement, selector: string) => {
  const element = root.querySelector<HTMLElement>(selector);
  expect(element, selector).not.toBeNull();
  element!.click();
};
const press = (root: HTMLElement, id: string, init: KeyboardEventInit) => {
  const capture = root.querySelector<HTMLElement>(`[data-shortcut-capture="${id}"]`);
  expect(capture).not.toBeNull();
  const event = new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init });
  capture!.dispatchEvent(event);
  return event;
};

beforeEach(() => {
  featureSettings.value = allFeaturesOn();
  // jsdom has no CSS.escape; the helper uses it to find the recording control to focus.
  if (typeof CSS === 'undefined') vi.stubGlobal('CSS', { escape: (value: string) => value });
});
afterEach(() => {
  resetFeatureSettings();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
});

describe('wireKeyboardSettings (HS2-60YA8A)', () => {
  it('records a chord: modifier-only keys keep waiting, a real key commits and persists', () => {
    const editor = mount();
    click(editor.root, '[data-action="edit-shortcut"][data-shortcut-id="new-ticket"]');
    expect(editor.capturingId.value).toBe('new-ticket');
    editor.render();
    const waiting = press(editor.root, 'new-ticket', { key: 'Meta', metaKey: true });
    expect(waiting.defaultPrevented).toBe(true);
    expect(editor.capturingId.value).toBe('new-ticket');
    expect(editor.persist).not.toHaveBeenCalled();
    press(editor.root, 'new-ticket', { key: 'u', metaKey: true, shiftKey: true });
    expect(editor.capturingId.value).toBeUndefined();
    expect(editor.overrides.value['new-ticket']).toEqual({ key: 'u', mod: true, shift: true, alt: false });
    expect(editor.persist).toHaveBeenLastCalledWith(editor.overrides.value);
    expect(editor.events.map((event) => event.kind)).toEqual(['capture', 'waiting', 'commit']);
    editor.dispose();
  });

  it('projects the primary modifier per platform: Ctrl records `mod` off Apple, Meta stays physical', () => {
    const editor = mount({ apple: false });
    click(editor.root, '[data-action="edit-shortcut"][data-shortcut-id="open-search"]');
    editor.render();
    press(editor.root, 'open-search', { key: 'p', ctrlKey: true });
    expect(editor.overrides.value['open-search']).toEqual({ key: 'p', mod: true, shift: false, alt: false });
    click(editor.root, '[data-action="edit-shortcut"][data-shortcut-id="undo"]');
    editor.render();
    press(editor.root, 'undo', { key: 'y', metaKey: true });
    expect(editor.overrides.value.undo).toEqual({ key: 'y', mod: false, shift: false, alt: false, meta: true });
    editor.dispose();
  });

  it('cancels by Escape or the Cancel button without persisting, then edits again', () => {
    const editor = mount();
    click(editor.root, '[data-action="edit-shortcut"][data-shortcut-id="undo"]');
    editor.render();
    press(editor.root, 'undo', { key: 'Escape' });
    expect(editor.capturingId.value).toBeUndefined();
    editor.render();
    click(editor.root, '[data-action="edit-shortcut"][data-shortcut-id="undo"]');
    editor.render();
    click(editor.root, '[data-action="cancel-shortcut-capture"]');
    expect(editor.capturingId.value).toBeUndefined();
    expect(editor.persist).not.toHaveBeenCalled();
    expect(editor.events).toEqual([
      { kind: 'capture', id: 'undo' },
      { kind: 'cancel', id: 'undo' },
      { kind: 'capture', id: 'undo' },
      { kind: 'cancel', id: 'undo' },
    ]);
    editor.dispose();
  });

  it('resets one rebinding, then all, and ignores reset of an unchanged shortcut', () => {
    const editor = mount({
      overrides: { undo: { key: 'u', mod: true }, redo: { key: 'r', mod: true } },
    });
    click(editor.root, '[data-action="reset-shortcut"][data-shortcut-id="undo"]');
    expect(editor.overrides.value).toEqual({ redo: { key: 'r', mod: true } });
    editor.render();
    // Unchanged rows render a disabled Reset; a programmatic click must still be a no-op.
    editor.root
      .querySelector<HTMLElement>('[data-action="reset-shortcut"][data-shortcut-id="undo"]')!
      .removeAttribute('disabled');
    click(editor.root, '[data-action="reset-shortcut"][data-shortcut-id="undo"]');
    expect(editor.persist).toHaveBeenCalledTimes(1);
    click(editor.root, '[data-action="reset-all-shortcuts"]');
    expect(editor.overrides.value).toEqual({});
    expect(editor.persist).toHaveBeenLastCalledWith({});
    expect(editor.events).toEqual([{ kind: 'reset', id: 'undo' }, { kind: 'reset-all' }]);
    editor.dispose();
  });

  it('ignores editors outside `within`, and every gesture after dispose', () => {
    const editor = mount({ within: '[data-only-this-editor]' });
    click(editor.root, '[data-action="edit-shortcut"][data-shortcut-id="undo"]');
    expect(editor.capturingId.value).toBeUndefined();
    editor.dispose();
    const unscoped = mount();
    unscoped.dispose();
    click(unscoped.root, '[data-action="edit-shortcut"][data-shortcut-id="undo"]');
    expect(unscoped.capturingId.value).toBeUndefined();
    expect(unscoped.events).toEqual([]);
  });

  it('runs its pending focus frames harmlessly after the editor and the CSS global are gone (HS2-6T2A5Z)', () => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => frames.push(callback));
    const editor = mount();
    click(editor.root, '[data-action="edit-shortcut"][data-shortcut-id="new-ticket"]');
    expect(editor.capturingId.value).toBe('new-ticket');
    // The suite's environment tears down before the nested frames run: the root leaves the document
    // and `CSS` is gone, as in the full unit run that reported unhandled errors.
    editor.dispose();
    document.body.replaceChildren();
    vi.stubGlobal('CSS', undefined);
    const focus = vi.spyOn(HTMLElement.prototype, 'focus');
    while (frames.length > 0)
      expect(() => {
        frames.shift()!(0);
      }).not.toThrow();
    expect(focus).not.toHaveBeenCalled();
  });

  it('focuses the recording control after its two frames while the editor is mounted', () => {
    const frames: FrameRequestCallback[] = [];
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => frames.push(callback));
    const editor = mount();
    click(editor.root, '[data-action="edit-shortcut"][data-shortcut-id="new-ticket"]');
    editor.render();
    while (frames.length > 0) frames.shift()!(0);
    expect(document.activeElement).toBe(editor.root.querySelector('[data-shortcut-capture="new-ticket"]'));
    editor.dispose();
  });
});
