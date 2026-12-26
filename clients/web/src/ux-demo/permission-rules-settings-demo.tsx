import { CatalogExample } from '@kerfjs/ui/catalog';

import { PermissionRulesSettings } from '../components/permission-rules-settings';
import { remoteProjectId } from '../remote-projects/identity';
import type { DemoModule } from './demo-module';
import {
  legacyPermissionDemoOpen,
  PERMISSION_RULES_DEMO,
  PERMISSION_RULES_DEMO_ORCHESTRATOR,
  permissionRulesDemoDialog,
  permissionRulesDemoEditor,
  permissionRulesDemoMenu,
  permissionRulesDemoPreview,
  permissionRulesDemoRules,
} from './setup-settings-demo';

const demoMenu = (surface: 'preview' | 'dialog') =>
  permissionRulesDemoMenu.value?.surface === surface ? permissionRulesDemoMenu.value : undefined;

/** Remembered permission answers: Kerf ListHeader with empty, listed, and revoke-error states. */
export function PermissionRulesSettingsDemo() {
  const remote = remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAV', 'demo');
  return (
    <>
      <CatalogExample label="No Remembered Answers">
        <PermissionRulesSettings rules={[]} />
      </CatalogExample>
      <CatalogExample label="Loading Remembered Answers">
        <PermissionRulesSettings rules={[]} loading />
      </CatalogExample>
      <CatalogExample label="Failed Initial Read and Retry">
        <PermissionRulesSettings rules={[]} message="Could not load remembered answers." refreshFailed />
      </CatalogExample>
      <CatalogExample label="Command Titles, Flowing Badges, and a Dedicated Reviewed-Match Dialog">
        <div data-demo-permission-rules>
          <PermissionRulesSettings
            rules={permissionRulesDemoRules.value}
            owner={{ id: remote, name: 'Studio · Demo Code Project', root: remote }}
            editor={permissionRulesDemoEditor.value}
            // HS2-KEMJYW: each surface shows the selection menu while it is open there.
            preview={{ ...permissionRulesDemoPreview.value, menu: demoMenu('preview') }}
            dialog={permissionRulesDemoDialog.value && { ...permissionRulesDemoDialog.value, menu: demoMenu('dialog') }}
          />
        </div>
      </CatalogExample>
      <CatalogExample label="Revoking, with a Failure Message">
        <PermissionRulesSettings
          rules={PERMISSION_RULES_DEMO}
          owner={{ id: 'demo', name: 'Demo Code Project', root: '/work/demo-code' }}
          revoking={[JSON.stringify(['/work/demo.hs2', '', 'Bash', 'rm -rf build'])]}
          message="Could not revoke the rule. The server is unavailable."
        />
      </CatalogExample>
      <CatalogExample label="Saved Match with a Failed List Refresh and Retry">
        <PermissionRulesSettings
          rules={PERMISSION_RULES_DEMO}
          owner={{ id: 'demo', name: 'Demo Code Project', root: '/work/demo-code' }}
          message="The list could not be refreshed. The server is unavailable."
          refreshFailed
        />
      </CatalogExample>
      {/* HS2-4K43DK: the orchestrator's rules are stored outside the locked vault. */}
      <CatalogExample label="Locked, with Orchestrator Answers">
        <PermissionRulesSettings
          rules={[PERMISSION_RULES_DEMO_ORCHESTRATOR]}
          owner={{ id: 'demo', name: 'Demo Code Project', root: '/work/demo-code' }}
          message="Remembered answers are locked. Restore the host credential store and encrypted rule file, then reload this page to retry."
          locked
        />
      </CatalogExample>
      <CatalogExample label="Discard Legacy Permission Answers">
        <div data-demo-permission-migration>
          <PermissionRulesSettings
            rules={[]}
            legacy={{
              sources: [{ id: 'git-legacy', name: 'Legacy Git', locator: '/work/demo.hs2' }],
              review: legacyPermissionDemoOpen.value
                ? {
                    projectId: 'demo',
                    sourceId: 'git-legacy',
                    busy: false,
                    preview: {
                      checkout: 'checkout:demo',
                      project_name: 'Demo',
                      source: 'git-legacy',
                      count: 1,
                    },
                  }
                : undefined,
            }}
          />
        </div>
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from setup-settings-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'permission-rules-settings': {
      catalogExamples: true,
      Demo: PermissionRulesSettingsDemo,
      reset: () => {
        permissionRulesDemoDialog.value = undefined;
        permissionRulesDemoPreview.value = undefined;
        permissionRulesDemoMenu.value = undefined;
      },
    },
  },
};
