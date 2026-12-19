import { Button } from '@kerfjs/ui/button';
import { Select } from '@kerfjs/ui/select';
import { signal } from 'kerfjs';

import { type SettingsCategory, settingsCategoryTitle } from '../components/settings-navigation';
import { createProjectSwitchSetting } from '../features/project-switch-setting';
import type { ShortcutChord } from '../keyboard-shortcuts';
import type { PermissionAutomationAction } from '../permission-notifications';
import type { ThemePreference } from '../theme-preference';
import { DEMO_ACTIONS } from './demo-actions';
import { DemoSettingsForm } from './demo-settings-form';
import { syncSettingsControls } from './settings-controls';

/**
 * Every SettingsWorkspace category, in navigator order: project categories, then app categories
 * (HS2-PS9BQV). `settings-workspace-demo.test.ts` pins it to the navigator's own order, so a new
 * category cannot ship without a demo fixture (HS2-ECXFFG).
 */
export const SETTINGS_WORKSPACE_DEMO_CATEGORIES: readonly SettingsCategory[] = [
  'project-general',
  'orchestration',
  'sources',
  'milestones',
  'automation',
  'groups',
  'ai',
  'guidance',
  'ticket-guidance',
  'commands',
  'lifecycle',
  'terminals',
  'permissions',
  'development-strategy',
  'claim-backends',
  'remote-change',
  'general',
  'accounts',
  'notifications',
  'terminal-memory',
  'devices',
  'projects',
  'keyboard',
  'features',
];

export const settingsWorkspaceSettings = {
  category: signal<SettingsCategory>('sources'),
  permissionAction: signal<PermissionAutomationAction>('off'),
  guidanceSource: signal<'empty' | 'registered'>('empty'),
  switchScenario: signal<'available' | 'read-refused' | 'save-refused'>('available'),
  theme: signal<ThemePreference>('auto'),
  showLoadingActivity: signal(true),
};

/**
 * The Keyboard category's own shortcut editor state (HS2-0DST65). `wireSetupSettingsDemo` drives
 * it through production's `wireKeyboardSettings`, scoped to this specimen; it never touches the
 * app runtime's shortcut signals or browser storage.
 */
export const settingsWorkspaceKeyboard = {
  overrides: signal<Record<string, ShortcutChord>>({}),
  capturingId: signal<string | undefined>(undefined),
};

const demoSwitchProject = { id: 'settings-demo', apiPath: '' };

function demoSwitch(defaultChecked: boolean) {
  let checked = defaultChecked;
  const { view, refresh, save, reset } = createProjectSwitchSetting({
    defaultChecked,
    read: () => {
      if (settingsWorkspaceSettings.switchScenario.value === 'read-refused')
        return Promise.reject(new Error('Could not read the setting.'));
      return Promise.resolve(checked);
    },
    write: (_project, next) => {
      if (settingsWorkspaceSettings.switchScenario.value === 'save-refused')
        return Promise.reject(new Error('The server refused this change.'));
      checked = next;
      return Promise.resolve(checked);
    },
    notifyFailure: () => undefined,
  });
  return {
    view: () => view(demoSwitchProject.id),
    save: (next: boolean) => save(demoSwitchProject, next),
    reset() {
      checked = defaultChecked;
      reset();
      void refresh(demoSwitchProject);
    },
  };
}

export const demoTerminalHistory = demoSwitch(false);
export const demoAutoGrouping = demoSwitch(true);

export function changeDemoSwitchScenario(value: (typeof settingsWorkspaceSettings.switchScenario)['value']) {
  settingsWorkspaceSettings.switchScenario.value = value;
  demoTerminalHistory.reset();
  demoAutoGrouping.reset();
}

export function resetSettingsWorkspaceDemo(root: ParentNode): void {
  settingsWorkspaceSettings.category.value = 'sources';
  settingsWorkspaceSettings.permissionAction.value = 'off';
  settingsWorkspaceSettings.guidanceSource.value = 'empty';
  settingsWorkspaceSettings.theme.value = 'auto';
  settingsWorkspaceSettings.showLoadingActivity.value = true;
  settingsWorkspaceKeyboard.overrides.value = {};
  settingsWorkspaceKeyboard.capturingId.value = undefined;
  changeDemoSwitchScenario('available');
  syncSettingsControls(root, 'settings-workspace', {
    values: {
      'workspace-category': 'sources',
      'workspace-permission-action': 'off',
      'workspace-guidance-source': 'empty',
      'workspace-switch-scenario': 'available',
    },
  });
}

export function SettingsWorkspaceSettings() {
  return (
    <DemoSettingsForm settings="settings-workspace">
      <Select
        name="workspace-category"
        label="Category"
        value={settingsWorkspaceSettings.category.value}
        choices={SETTINGS_WORKSPACE_DEMO_CATEGORIES.map((value) => ({ value, label: settingsCategoryTitle(value) }))}
      />
      <Select
        name="workspace-guidance-source"
        label="Guidance Source"
        hint="Applies to the Project guidance category."
        value={settingsWorkspaceSettings.guidanceSource.value}
        choices={[
          { value: 'empty', label: 'No Registered Source' },
          { value: 'registered', label: 'Registered Source' },
        ]}
      />
      <Select
        name="workspace-permission-action"
        label="Permission Automation"
        hint="Applies to the Permissions category: any decision other than Off enables the delay."
        value={settingsWorkspaceSettings.permissionAction.value}
        choices={[
          { value: 'off', label: 'Off' },
          { value: 'allow', label: 'Auto-Allow' },
          { value: 'deny', label: 'Auto-Deny' },
        ]}
      />
      <Select
        name="workspace-switch-scenario"
        label="Switch Service"
        hint="Applies to Terminal History and Automatic Grouping."
        value={settingsWorkspaceSettings.switchScenario.value}
        choices={[
          { value: 'available', label: 'Available' },
          { value: 'read-refused', label: 'Read Failed' },
          { value: 'save-refused', label: 'Save Refused' },
        ]}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}
