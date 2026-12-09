import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { KeyboardSettings } from '../components/keyboard-settings';
import { type KeyboardSettingsEvent, wireKeyboardSettings } from '../components/keyboard-settings-interactions';
import { formatChord, type ShortcutChord, shortcutDef } from '../keyboard-shortcuts';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { syncSettingsControls } from './settings-controls';

/** The platform whose primary modifier the demo records and displays: Cmd (Apple) or Ctrl. */
export type KeyboardSettingsDemoPlatform = 'apple' | 'other';
/** The demo's starting rebindings: none, or one that collides with Open Search (HS2-60YA8A). */
export type KeyboardSettingsDemoPreset = 'defaults' | 'conflict';

/** Toggle Left Sidebar rebound onto Open Search's default chord, so both rows warn. */
const CONFLICT_PRESET: Readonly<Record<string, ShortcutChord>> = {
  'toggle-left-sidebar': { key: 'k', mod: true },
};

function presetOverrides(preset: KeyboardSettingsDemoPreset): Record<string, ShortcutChord> {
  return preset === 'conflict' ? { ...CONFLICT_PRESET } : {};
}

/**
 * The demo's own shortcut editor state (HS2-60YA8A). It never touches the app runtime's shortcut
 * signals, the global shortcut dispatcher, or browser storage: "saving" only updates these signals.
 */
export const keyboardSettingsDemo = {
  platform: signal<KeyboardSettingsDemoPlatform>('apple'),
  preset: signal<KeyboardSettingsDemoPreset>('defaults'),
  overrides: signal<Record<string, ShortcutChord>>({}),
  capturingId: signal<string | undefined>(undefined),
  event: signal(''),
};

const isApple = () => keyboardSettingsDemo.platform.value === 'apple';

/** Project the editor onto Apple (⌘) or Windows and Linux (Ctrl); an in-progress recording ends. */
export function setKeyboardSettingsDemoPlatform(platform: KeyboardSettingsDemoPlatform): void {
  keyboardSettingsDemo.platform.value = platform;
  keyboardSettingsDemo.capturingId.value = undefined;
  keyboardSettingsDemo.event.value = '';
}

/** Restart from the chosen starting rebindings. */
export function setKeyboardSettingsDemoPreset(preset: KeyboardSettingsDemoPreset): void {
  keyboardSettingsDemo.preset.value = preset;
  keyboardSettingsDemo.overrides.value = presetOverrides(preset);
  keyboardSettingsDemo.capturingId.value = undefined;
  keyboardSettingsDemo.event.value = '';
}

export function resetKeyboardSettingsDemo(root: ParentNode): void {
  setKeyboardSettingsDemoPlatform('apple');
  setKeyboardSettingsDemoPreset('defaults');
  syncSettingsControls(root, 'keyboard-settings', { values: { platform: 'apple', preset: 'defaults' } });
}

/** The demo's report of what the production editor would have saved or changed. */
export function describeKeyboardSettingsEvent(event: KeyboardSettingsEvent, apple: boolean): string {
  if (event.kind === 'reset-all') return 'Reset all shortcuts to their defaults (demo only, not saved)';
  const label = shortcutDef(event.id)?.label ?? event.id;
  switch (event.kind) {
    case 'capture':
      return `Recording a new shortcut for ${label}`;
    case 'waiting':
      return `Still recording ${label}: add a non-modifier key`;
    case 'cancel':
      return `Kept the ${label} shortcut`;
    case 'commit':
      return `Set ${label} to ${formatChord(event.chord, apple)} (demo only, not saved)`;
    case 'reset':
      return `Reset ${label} to its default (demo only, not saved)`;
  }
}

export function KeyboardSettingsDemo() {
  return (
    <>
      <CatalogExample label="Shortcut Editor" rootAttributes={{ 'data-keyboard-settings-demo': '' }}>
        <KeyboardSettings
          overrides={keyboardSettingsDemo.overrides.value}
          capturingId={keyboardSettingsDemo.capturingId.value}
          apple={isApple()}
        />
      </CatalogExample>
      <DemoEvent>{keyboardSettingsDemo.event.value}</DemoEvent>
    </>
  );
}

export function KeyboardSettingsDemoSettings() {
  return (
    <DemoSettingsForm settings="keyboard-settings">
      <Select
        name="platform"
        label="Platform"
        value={keyboardSettingsDemo.platform.value}
        choices={[
          { value: 'apple', label: 'Apple (⌘)' },
          { value: 'other', label: 'Windows and Linux (Ctrl)' },
        ]}
      />
      <Select
        name="preset"
        label="Starting Bindings"
        value={keyboardSettingsDemo.preset.value}
        choices={[
          { value: 'defaults', label: 'Defaults' },
          { value: 'conflict', label: 'Conflicting Rebinding' },
        ]}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/**
 * Drive the specimen through production's `wireKeyboardSettings`, scoped to the demo example and
 * bound to the demo's own signals with no storage (HS2-60YA8A).
 */
function wireKeyboardSettingsDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  demoListeners.add(
    delegate(root, 'change', '[data-settings="keyboard-settings"] [name="platform"]', (_event, target) => {
      setKeyboardSettingsDemoPlatform((target as FormControl).value as KeyboardSettingsDemoPlatform);
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="keyboard-settings"] [name="preset"]', (_event, target) => {
      setKeyboardSettingsDemoPreset((target as FormControl).value as KeyboardSettingsDemoPreset);
    }),
  );
  demoListeners.add(
    wireKeyboardSettings(root, {
      overrides: keyboardSettingsDemo.overrides,
      capturingId: keyboardSettingsDemo.capturingId,
      apple: isApple,
      within: '[data-keyboard-settings-demo]',
      persist: () => {
        // The demo keeps its rebindings in memory only (persistence isolation, HS2-60YA8A).
      },
      report: (event) => {
        keyboardSettingsDemo.event.value = describeKeyboardSettingsEvent(event, isApple());
      },
    }),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The catalog entry this file renders (split by HS2-3QQK5Q; wired by HS2-60YA8A). */
export const demoModule: DemoModule = {
  entries: {
    'keyboard-settings': {
      catalogExamples: true,
      Demo: KeyboardSettingsDemo,
      Settings: KeyboardSettingsDemoSettings,
      reset: resetKeyboardSettingsDemo,
    },
  },
  wire: wireKeyboardSettingsDemo,
};
