import { CatalogExample } from '@kerfjs/ui/catalog';

import { StandbySettings } from '../components/standby-settings';
import type { DemoModule } from './demo-module';

const SETTINGS = {
  defaults: { enabled: true, idle_minutes: 15 },
  configured: { enabled: null, idle_minutes: null },
  effective: { enabled: true, idle_minutes: 15 },
};

/** App Settings → General → Standby in its states. */
export function StandbySettingsDemo() {
  return (
    <>
      <CatalogExample label="Defaults">
        <StandbySettings settings={SETTINGS} />
      </CatalogExample>
      <CatalogExample label="Off">
        <StandbySettings
          settings={{
            ...SETTINGS,
            configured: { enabled: false, idle_minutes: null },
            effective: { enabled: false, idle_minutes: 15 },
          }}
        />
      </CatalogExample>
      <CatalogExample label="Set From the CLI" note="A threshold outside the presets is still listed and selected.">
        <StandbySettings
          settings={{
            ...SETTINGS,
            configured: { enabled: null, idle_minutes: 45 },
            effective: { enabled: true, idle_minutes: 45 },
          }}
        />
      </CatalogExample>
      <CatalogExample label="Loading">
        <StandbySettings />
      </CatalogExample>
      <CatalogExample label="Save Failed">
        <StandbySettings
          settings={SETTINGS}
          saveError="Could not save Standby settings. The changes could not be written."
        />
      </CatalogExample>
      <CatalogExample label="Read Unavailable">
        <StandbySettings readError="Standby settings are unavailable on this server." />
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders (split from standby-demo.tsx, HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'standby-settings': { catalogExamples: true, Demo: StandbySettingsDemo } },
};
