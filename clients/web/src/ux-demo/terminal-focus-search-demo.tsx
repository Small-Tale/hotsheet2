import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';

import { TerminalFocusSearch } from '../components/terminal-focus-search';
import { terminalDrawerSearch } from '../terminal-search';
import type { DemoModule } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import {
  resetTerminalFocusSearchDemo,
  TERMINAL_SEARCH_DEMO_CHOICES,
  terminalSearchDemoModel,
  terminalSearchDemoResults,
  terminalSearchDemoState,
} from './terminal-components-demo';

/** The phone search bar's states share the rail demo's fixtures (HS2-7HPXCY); Collapsed shows the bar before typing. */
export function TerminalFocusSearchSettings() {
  return (
    <DemoSettingsForm settings="terminal-focus-search">
      <Select
        name="search-state"
        label="Terminal Search"
        value={terminalSearchDemoState.value}
        choices={TERMINAL_SEARCH_DEMO_CHOICES}
      />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** The phone full-screen search bar (HS2-7HPXCY) over the shared demo model, with production's drawer mapping. */
export function TerminalFocusSearchDemo() {
  const search = terminalDrawerSearch(
    terminalSearchDemoModel,
    true,
    terminalSearchDemoModel.state.value.query ? terminalSearchDemoResults.value : undefined,
  );
  return (
    <CatalogExample
      label="Phone Search Bar"
      note="Choose a search state in Settings. Previous and Next step the reported match; the results line shows once there is a query."
      viewport={{ width: 'compact', frame: 'solid', overflow: 'hidden' }}
    >
      <TerminalFocusSearch
        model={search.model}
        count={search.count}
        hasMatches={search.hasMatches}
        hasQuery={search.hasQuery}
      />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from terminal-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'terminal-focus-search': {
      catalogExamples: true,
      Demo: TerminalFocusSearchDemo,
      Settings: TerminalFocusSearchSettings,
      reset: resetTerminalFocusSearchDemo,
    },
  },
};
