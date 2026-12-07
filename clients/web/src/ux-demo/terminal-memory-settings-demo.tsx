import { CatalogExample } from '@kerfjs/ui/catalog';

import { TerminalMemorySettings } from '../components/terminal-memory-settings';
import type { DemoModule } from './demo-module';
import { DEMO_TERMINAL_LIMITS, DEMO_TERMINAL_LIMITS_CONFIGURED } from './fixtures';

/** App Settings → Terminal memory (HS2-Y5DYC0): every state the settings page renders. */
export function TerminalMemorySettingsDemo() {
  return (
    <>
      <CatalogExample label="Memory-Derived Defaults">
        <TerminalMemorySettings limits={DEMO_TERMINAL_LIMITS} />
      </CatalogExample>
      {/* A value set from the CLI outside the presets is still listed and selected. */}
      <CatalogExample label="Explicit Limits">
        <TerminalMemorySettings limits={DEMO_TERMINAL_LIMITS_CONFIGURED} />
      </CatalogExample>
      <CatalogExample label="Another Device">
        <TerminalMemorySettings
          limits={DEMO_TERMINAL_LIMITS}
          deviceDefaults={{ historyLines: 5_000, warmTerminals: 12 }}
        />
      </CatalogExample>
      <CatalogExample label="Unknown Memory">
        <TerminalMemorySettings limits={{ ...DEMO_TERMINAL_LIMITS, physical_memory_bytes: null }} />
      </CatalogExample>
      <CatalogExample label="Loading">
        <TerminalMemorySettings />
      </CatalogExample>
      <CatalogExample label="Save Failed">
        <TerminalMemorySettings
          limits={DEMO_TERMINAL_LIMITS}
          saveError="Could not save terminal memory settings. The changes could not be written."
        />
      </CatalogExample>
      <CatalogExample label="Read Unavailable">
        <TerminalMemorySettings readError="Terminal memory settings are unavailable on this server." />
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
    'terminal-memory-settings': { catalogExamples: true, Demo: TerminalMemorySettingsDemo },
  },
};
