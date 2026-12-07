import { CatalogExample } from '@kerfjs/ui/catalog';

import { CodexInstructionBudgetBanner } from '../components/codex-instruction-budget-banner';
import type { DemoModule } from './demo-module';

/** A user's own Codex instruction budget below what the project's instructions need (HS2-XQPB6Q). */
export function CodexInstructionBudgetBannerDemo() {
  return (
    <CatalogExample label="Budget Below Instructions">
      <CodexInstructionBudgetBanner notice={{ path: '.codex/config.toml', value: 40000, needed: 59768 }} />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-chrome-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'codex-instruction-budget-banner': { catalogExamples: true, Demo: CodexInstructionBudgetBannerDemo },
  },
};
