import { CatalogExample } from '@kerfjs/ui/catalog';

import { AiToolSettings } from '../components/ai-tool-settings';
import type { DemoModule } from './demo-module';
import { demoAiTools } from './project-sidebar-demo';

export function AiToolSettingsDemo() {
  return (
    <>
      <CatalogExample label="Backup Configured">
        <AiToolSettings
          tools={demoAiTools}
          selection={{ tool: 'codex', fallback_tools: ['claude'], model: 'gpt-5.6', effort: 'high' }}
          saveError="The server refused the requested AI defaults."
        />
      </CatalogExample>
      <CatalogExample label="Add Backup">
        <AiToolSettings tools={demoAiTools} selection={{ tool: 'codex', model: 'gpt-5.6' }} />
      </CatalogExample>
      {/* Reorderable backup rows with their "…" menus, and a provider left to add (HS2-83KTJF, HS2-CKEHAW). */}
      <CatalogExample label="Ordered Backups">
        <AiToolSettings
          tools={[
            ...demoAiTools,
            ...demoAiTools.slice(0, 1).flatMap((tool) => [
              { ...tool, id: 'gemini', display_name: 'Gemini' },
              { ...tool, id: 'qwen', display_name: 'Qwen' },
            ]),
          ]}
          selection={{ tool: 'codex', fallback_tools: ['qwen', 'claude'], model: 'gpt-5.6' }}
        />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ai-tool-settings': { catalogExamples: true, Demo: AiToolSettingsDemo },
  },
};
