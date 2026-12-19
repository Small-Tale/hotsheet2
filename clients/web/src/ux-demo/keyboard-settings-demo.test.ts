import { readFileSync } from 'node:fs';

import { beforeEach, describe, expect, it } from 'vitest';

import {
  describeKeyboardSettingsEvent,
  KeyboardSettingsDemo,
  keyboardSettingsDemo,
  KeyboardSettingsDemoSettings,
  resetKeyboardSettingsDemo,
  setKeyboardSettingsDemoPlatform,
  setKeyboardSettingsDemoPreset,
} from './keyboard-settings-demo';

function fakeRoot() {
  const controls: Record<string, { value: string; checked: boolean }> = {
    platform: { value: 'other', checked: false },
    preset: { value: 'conflict', checked: false },
  };
  const root = {
    querySelector: (selector: string) => controls[/\[name="([^"]+)"\]/.exec(selector)?.[1] ?? ''] ?? null,
  } as unknown as ParentNode;
  return { root, controls };
}

describe('KeyboardSettings demo (HS2-60YA8A)', () => {
  beforeEach(() => {
    resetKeyboardSettingsDemo(fakeRoot().root);
  });

  it('renders the production editor from its own state with platform and starting-binding settings', () => {
    const markup = String(KeyboardSettingsDemo());
    expect(markup).toContain('data-keyboard-settings-demo');
    expect(markup).toContain('data-component="keyboard-settings"');
    expect(markup).toContain('⌘K');
    const settings = String(KeyboardSettingsDemoSettings());
    expect(settings).toContain('data-settings="keyboard-settings"');
    expect(settings).toContain('Windows and Linux (Ctrl)');
    expect(settings).toContain('Conflicting Rebinding');
  });

  it('projects chords onto the chosen platform and ends a recording on switch', () => {
    keyboardSettingsDemo.capturingId.value = 'undo';
    setKeyboardSettingsDemoPlatform('other');
    expect(keyboardSettingsDemo.capturingId.value).toBeUndefined();
    const markup = String(KeyboardSettingsDemo());
    expect(markup).toContain('Ctrl+K');
    expect(markup).not.toContain('⌘K');
  });

  it('starts from a conflicting rebinding that warns on both rows, and resets everything', () => {
    setKeyboardSettingsDemoPreset('conflict');
    const markup = String(KeyboardSettingsDemo());
    expect(markup).toContain('Also used by “Open Search”');
    expect(markup).toContain('Also used by “Toggle Left Sidebar”');
    keyboardSettingsDemo.event.value = 'stale';
    const { root, controls } = fakeRoot();
    resetKeyboardSettingsDemo(root);
    expect(keyboardSettingsDemo.overrides.value).toEqual({});
    expect(keyboardSettingsDemo.platform.value).toBe('apple');
    expect(keyboardSettingsDemo.event.value).toBe('');
    expect(controls.platform?.value).toBe('apple');
    expect(controls.preset?.value).toBe('defaults');
  });

  it('describes every editor gesture with the platform chord and no-save wording', () => {
    const chord = { key: 'u', mod: true, shift: true };
    expect(describeKeyboardSettingsEvent({ kind: 'commit', id: 'new-ticket', chord }, true)).toBe(
      'Set New Ticket to ⌘⇧U (demo only, not saved)',
    );
    expect(describeKeyboardSettingsEvent({ kind: 'commit', id: 'new-ticket', chord }, false)).toBe(
      'Set New Ticket to Ctrl+Shift+U (demo only, not saved)',
    );
    expect(describeKeyboardSettingsEvent({ kind: 'waiting', id: 'undo' }, true)).toBe(
      'Still recording Undo: add a non-modifier key',
    );
    expect(describeKeyboardSettingsEvent({ kind: 'capture', id: 'undo' }, true)).toBe(
      'Recording a new shortcut for Undo',
    );
    expect(describeKeyboardSettingsEvent({ kind: 'cancel', id: 'undo' }, true)).toBe('Kept the Undo shortcut');
    expect(describeKeyboardSettingsEvent({ kind: 'reset', id: 'undo' }, true)).toBe(
      'Reset Undo to its default (demo only, not saved)',
    );
    expect(describeKeyboardSettingsEvent({ kind: 'reset-all' }, true)).toBe(
      'Reset all shortcuts to their defaults (demo only, not saved)',
    );
  });

  it('never imports the runtime shortcut store or browser storage (persistence isolation)', () => {
    const source = readFileSync(new URL('./keyboard-settings-demo.tsx', import.meta.url), 'utf8');
    expect(source).not.toMatch(/localStorage|sessionStorage|saveShortcutOverrides|loadShortcutOverrides/u);
    expect(source).not.toMatch(/from '\.\.\/app\/runtime'/u);
  });
});
