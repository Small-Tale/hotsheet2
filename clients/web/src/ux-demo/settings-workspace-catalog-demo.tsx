import { CatalogExample } from '@kerfjs/ui/catalog';

import { DEFAULT_TICKET_CATEGORIES } from '../components/category-presentation';
import { draftFromDevelopmentReport } from '../components/development-strategy-settings-interactions';
import { SettingsWorkspace } from '../components/settings-workspace';
import { ticketGuidanceRows } from '../ticket-guidance';
import { automationSettingsWorkspaceFixture } from './automation-settings-demo';
import { claimBackendSettingsWorkspaceFixture } from './claim-backend-settings-demo';
import type { DemoModule } from './demo-module';
import { DEMO_DEVELOPMENT_REPORT } from './development-strategy-settings-demo';
import { featureSettingsWorkspaceFixture } from './feature-settings-demo';
import { DEMO_ACCOUNTS, DEMO_PROJECT_SOURCES, DEMO_TERMINAL_LIMITS } from './fixtures';
import { milestoneSettingsWorkspaceFixture } from './milestone-settings-demo';
import { notificationSettingsWorkspaceFixture } from './notification-settings-demo';
import { orchestrationSettingsWorkspaceFixture } from './orchestration-settings-demo';
import { registeredProjectsSettingsWorkspaceFixture } from './registered-projects-settings-demo';
import { remoteChangeSettingsWorkspaceFixture } from './remote-change-settings-demo';
import { remoteDevicesSettingsWorkspaceFixture } from './remote-devices-settings-demo';
import {
  demoAutoGrouping,
  demoTerminalHistory,
  resetSettingsWorkspaceDemo,
  settingsWorkspaceKeyboard,
  SettingsWorkspaceSettings,
  settingsWorkspaceSettings,
} from './settings-workspace-demo';
import { ticketGroupSettingsWorkspaceFixture } from './ticket-group-settings-demo';
import { TICKET_GUIDANCE_DEMO_MACHINE, ticketGuidanceDemoProvenance } from './ticket-guidance-settings-demo';

export function SettingsWorkspaceDemo() {
  return (
    <CatalogExample
      label="Interactive"
      viewport={{ width: 'full' }}
      rootAttributes={{ 'data-settings-workspace-demo': '' }}
    >
      <SettingsWorkspace
        category={settingsWorkspaceSettings.category.value}
        sources={{ sources: DEMO_PROJECT_SOURCES.slice(0, 1) }}
        accounts={{ accounts: DEMO_ACCOUNTS }}
        ai={{ tools: [], selection: { tool: 'codex' }, loading: false, message: '' }}
        guidance={{
          loading: false,
          message: '',
          query: '',
          repository: 'https://github.com/Small-Tale/ai-playbook.git',
          sourceRef: 'v1.2.0',
          sourceId: 'ai-playbook',
          ownerFilter: '',
          tagFilter: '',
          overview: {
            owner: 'builtin',
            explicit_selection: settingsWorkspaceSettings.guidanceSource.value === 'registered',
            default_repository: 'https://github.com/Small-Tale/ai-playbook.git',
            sources:
              settingsWorkspaceSettings.guidanceSource.value === 'registered'
                ? [
                    {
                      id: 'ai-playbook',
                      repository: 'https://github.com/Small-Tale/ai-playbook.git',
                      requested_ref: 'v1.2.0',
                      commit: '7cb9499a655a15213666d684a6659db43f840acf',
                      rules: [
                        {
                          name: 'hotsheet-visual-qa',
                          version: 2,
                          installed_version: 1,
                          description: 'Visual review of rendered changes',
                          owner: 'hotsheet',
                          tags: ['ui', 'testing'],
                          selected: true,
                        },
                      ],
                      skills: [{ name: 'example-skill', selected: false }],
                    },
                  ]
                : [],
          },
        }}
        commands={{ commands: [] }}
        lifecycle={{ days: 30 }}
        terminals={demoTerminalHistory.view()}
        terminalMemory={{ limits: DEMO_TERMINAL_LIMITS }}
        permissions={{
          automation: { action: settingsWorkspaceSettings.permissionAction.value, delayMs: 60_000 },
          delays: [0, 15_000, 60_000, 120_000],
        }}
        columns={{ hideVerified: false, autoGroup: demoAutoGrouping.view() }}
        developmentStrategy={{
          report: DEMO_DEVELOPMENT_REPORT,
          draft: draftFromDevelopmentReport(DEMO_DEVELOPMENT_REPORT),
        }}
        general={{
          showLoadingActivity: settingsWorkspaceSettings.showLoadingActivity.value,
          theme: settingsWorkspaceSettings.theme.value,
        }}
        // HS2-0DST65: the Keyboard category records into its own demo-only signals.
        keyboard={{
          overrides: settingsWorkspaceKeyboard.overrides.value,
          capturingId: settingsWorkspaceKeyboard.capturingId.value,
          apple: true,
        }}
        // HS2-ECXFFG: each remaining category shows its own catalog entry's synthetic fixture.
        orchestration={orchestrationSettingsWorkspaceFixture()}
        milestones={milestoneSettingsWorkspaceFixture()}
        automation={automationSettingsWorkspaceFixture()}
        claimBackends={claimBackendSettingsWorkspaceFixture()}
        remoteChange={remoteChangeSettingsWorkspaceFixture()}
        groups={ticketGroupSettingsWorkspaceFixture()}
        notifications={notificationSettingsWorkspaceFixture()}
        devices={remoteDevicesSettingsWorkspaceFixture()}
        projects={registeredProjectsSettingsWorkspaceFixture()}
        features={featureSettingsWorkspaceFixture()}
        // HS2-850DRZ: Project Settings › Ticket guidance (HS2-6HNKGA) with its catalog entry's configured layers.
        ticketGuidance={{
          rows: ticketGuidanceRows(ticketGuidanceDemoProvenance(), DEFAULT_TICKET_CATEGORIES),
          machine: TICKET_GUIDANCE_DEMO_MACHINE,
        }}
      />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from setup-settings-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'settings-workspace': {
      catalogExamples: true,
      Demo: SettingsWorkspaceDemo,
      Settings: SettingsWorkspaceSettings,
      reset: resetSettingsWorkspaceDemo,
    },
  },
};
