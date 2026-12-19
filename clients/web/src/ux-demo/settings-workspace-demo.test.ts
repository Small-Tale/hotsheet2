import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { SETTINGS_CATEGORY_ORDER } from '../components/settings-navigation';
import { defined } from '../test-defined';
import { SettingsWorkspaceDemo } from './settings-workspace-catalog-demo';
import {
  resetSettingsWorkspaceDemo,
  SETTINGS_WORKSPACE_DEMO_CATEGORIES,
  settingsWorkspaceKeyboard,
  SettingsWorkspaceSettings,
  settingsWorkspaceSettings,
} from './settings-workspace-demo';

describe('SettingsWorkspace demo settings (HS2-PS9BQV)', () => {
  it('HS2-ECXFFG: covers exactly the navigator categories, in navigator order, with none excluded', () => {
    expect(SETTINGS_WORKSPACE_DEMO_CATEGORIES).toEqual(SETTINGS_CATEGORY_ORDER);
  });

  it('HS2-ECXFFG: renders each category through the shipped SettingsWorkspace with its fixture', () => {
    for (const category of SETTINGS_WORKSPACE_DEMO_CATEGORIES) {
      settingsWorkspaceSettings.category.value = category;
      const markup = String(SettingsWorkspaceDemo());
      expect(markup, category).toContain(`data-settings-category="${category}"`);
    }
    settingsWorkspaceSettings.category.value = 'orchestration';
    expect(String(SettingsWorkspaceDemo())).toContain('demo-api');
    settingsWorkspaceSettings.category.value = 'groups';
    expect(String(SettingsWorkspaceDemo())).toContain('Launch readiness');
    settingsWorkspaceSettings.category.value = 'sources';
  });

  it('offers every settings category, the permission automation states, and a reset', () => {
    const markup = String(SettingsWorkspaceSettings());
    expect(markup).toContain('name="workspace-category"');
    expect(markup).toContain('name="workspace-permission-action"');
    expect(markup).toContain('name="workspace-guidance-source"');
    expect(markup).toContain('name="workspace-switch-scenario"');
    expect(markup).toContain('data-action="reset-settings"');
  });

  it('resets state and the live controls to the sources category with automation off', () => {
    settingsWorkspaceSettings.category.value = 'permissions';
    settingsWorkspaceSettings.permissionAction.value = 'deny';
    settingsWorkspaceSettings.guidanceSource.value = 'registered';
    settingsWorkspaceSettings.switchScenario.value = 'save-refused';
    const controls: Record<string, { value: string; checked: boolean }> = {
      'workspace-category': { value: 'permissions', checked: false },
      'workspace-permission-action': { value: 'deny', checked: false },
      'workspace-guidance-source': { value: 'registered', checked: false },
      'workspace-switch-scenario': { value: 'save-refused', checked: false },
    };
    const root = {
      querySelector: (selector: string) => {
        const match = /\[name="([^"]+)"\]/.exec(selector);
        return match ? (controls[defined(match[1])] ?? null) : null;
      },
    } as unknown as ParentNode;
    resetSettingsWorkspaceDemo(root);
    expect(settingsWorkspaceSettings.category.value).toBe('sources');
    expect(settingsWorkspaceSettings.permissionAction.value).toBe('off');
    expect(settingsWorkspaceSettings.guidanceSource.value).toBe('empty');
    expect(settingsWorkspaceSettings.switchScenario.value).toBe('available');
    expect(controls['workspace-category']?.value).toBe('sources');
    expect(controls['workspace-permission-action']?.value).toBe('off');
    expect(controls['workspace-guidance-source']?.value).toBe('empty');
    expect(controls['workspace-switch-scenario']?.value).toBe('available');
  });

  it('HS2-0DST65: renders the Keyboard category from its own editor state and resets it', () => {
    settingsWorkspaceSettings.category.value = 'keyboard';
    settingsWorkspaceKeyboard.overrides.value = { 'new-ticket': { key: 'u', mod: true, shift: true } };
    settingsWorkspaceKeyboard.capturingId.value = 'undo';
    const markup = String(SettingsWorkspaceDemo());
    expect(markup).toContain('data-settings-workspace-demo');
    expect(markup).toContain('⌘⇧U');
    expect(markup).toMatch(
      /data-shortcut-id="undo"[^>]*data-capturing="true"|data-capturing="true"[^>]*data-shortcut-id="undo"/u,
    );
    resetSettingsWorkspaceDemo({ querySelector: () => null } as unknown as ParentNode);
    expect(settingsWorkspaceKeyboard.overrides.value).toEqual({});
    expect(settingsWorkspaceKeyboard.capturingId.value).toBeUndefined();
  });

  it('HS2-0DST65: wires the workspace editor in isolation, never through the runtime store or storage', () => {
    const read = (file: string) => readFileSync(new URL(file, import.meta.url), 'utf8');
    const wiring = read('./setup-settings-demo.tsx');
    expect(wiring).toContain("within: '[data-settings-workspace-demo]'");
    expect(wiring).toContain('overrides: settingsWorkspaceKeyboard.overrides');
    for (const file of ['./setup-settings-demo.tsx', './settings-workspace-demo.tsx']) {
      expect(read(file), file).not.toMatch(/localStorage|sessionStorage|saveShortcutOverrides|loadShortcutOverrides/u);
      expect(read(file), file).not.toMatch(/from '\.\.\/app\/runtime'/u);
    }
  });
});
