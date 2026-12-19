import { CatalogExample, CatalogExampleStack } from '@kerfjs/ui/catalog';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { IntegrationStrategyReport } from '../api';
import {
  changeIntegrationAllowField,
  type IntegrationAllowDraft,
  integrationAllowDraft,
} from '../components/integration-policy-interactions';
import { IntegrationPolicySettings } from '../components/integration-policy-settings';
import { COMMANDS_AND_AI_ACTIONS, INTEGRATION_ALLOW_DIALOG } from '../interaction-attrs/commands-and-ai';
import type { DemoModule } from './demo-module';

const REGISTRY: IntegrationStrategyReport['registry'] = [
  { name: 'serial', implemented: true, ticket: 'HS2-NEY1QH', summary: 'One handoff at a time.' },
  { name: 'batch', implemented: true, ticket: 'HS2-9G0M3V', summary: 'Several reviewed handoffs per push.' },
  {
    name: 'ci-staged',
    implemented: true,
    ticket: 'HS2-GT57BQ',
    summary: 'Staged batches; main moves only to a green SHA.',
  },
  {
    name: 'pr-review',
    implemented: true,
    ticket: 'HS2-SHA5NM',
    summary: 'One pull request per ticket, merged by the code host after approval and CI.',
  },
];

/** Synthetic policies; never reads a running checkout (HS2-NJZ495). */
const SERIAL_DEFAULT: IntegrationStrategyReport = {
  policy: {
    default: 'serial',
    allowed: [{ strategy: 'batch', reason: 'Synthetic throughput review', circuit_breaker: { max_red_batches: 2 } }],
  },
  registry: REGISTRY,
};
const STAGED_DEFAULT: IntegrationStrategyReport = {
  policy: {
    default: 'ci-staged',
    allowed: [{ strategy: 'ci-staged', reason: 'Synthetic green-main goal', staging_branch: 'integration' }],
  },
  registry: REGISTRY,
};

/** HS2-SHA5NM: a project whose integrator merges each ticket's approved pull request. */
const PR_REVIEW_DEFAULT: IntegrationStrategyReport = {
  policy: {
    default: 'pr-review',
    allowed: [{ strategy: 'pr-review', reason: 'Synthetic review requirement' }],
  },
  registry: REGISTRY,
};

export const integrationAllowDemo = signal<IntegrationAllowDraft | undefined>(undefined);

export function IntegrationPolicySettingsDemo() {
  return (
    <CatalogExampleStack>
      <CatalogExample label="Serial Default, Batch Allowed" viewport={{ width: 'full' }}>
        <IntegrationPolicySettings report={SERIAL_DEFAULT} allow={integrationAllowDemo.value} />
      </CatalogExample>
      <CatalogExample label="CI Staged Default" viewport={{ width: 'full' }}>
        <IntegrationPolicySettings report={STAGED_DEFAULT} />
      </CatalogExample>
      <CatalogExample label="PR Review Default" viewport={{ width: 'full' }}>
        <IntegrationPolicySettings report={PR_REVIEW_DEFAULT} />
      </CatalogExample>
    </CatalogExampleStack>
  );
}

/** Allow… opens the real dialog for its row; its fields, Cancel, Allow and Escape behave as in Settings. */
function wireIntegrationPolicyDemo(root: HTMLElement): () => void {
  const lifetime = createScope();
  const close = () => {
    integrationAllowDemo.value = undefined;
  };
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.allowIntegrationMode.selector, (_event, target) => {
      const mode = target.closest<HTMLElement>('[data-integration-mode-action]')?.dataset.integrationModeAction;
      if (mode === 'batch' || mode === 'ci-staged' || mode === 'pr-review')
        integrationAllowDemo.value = integrationAllowDraft(mode);
    }),
  );
  lifetime.add(
    delegate(root, 'change', `${INTEGRATION_ALLOW_DIALOG.selector} [name^="integration-allow-"]`, (_event, target) => {
      const control = target as HTMLInputElement,
        draft = integrationAllowDemo.peek();
      if (draft)
        integrationAllowDemo.value = changeIntegrationAllowField(
          draft,
          control.name.slice('integration-allow-'.length),
          control.value,
        );
    }),
  );
  lifetime.add(delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.cancelIntegrationAllow.selector, close));
  lifetime.add(delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.saveIntegrationAllow.selector, close));
  lifetime.add(
    delegate(root, 'kui-request-close', INTEGRATION_ALLOW_DIALOG.selector, (event) => {
      event.preventDefault();
      close();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}

export const demoModule: DemoModule = {
  entries: {
    'integration-policy-settings': {
      catalogExamples: true,
      Demo: IntegrationPolicySettingsDemo,
      reset: () => {
        integrationAllowDemo.value = undefined;
      },
    },
  },
  wire: wireIntegrationPolicyDemo,
};
