import { Button } from '@kerfjs/ui/button';
import { CatalogExample, CatalogExampleStack } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { StatsThisMac } from '../components/stats-this-mac';
import type { HostHealthResourceState } from '../host-health-resource';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { hostHealthFixture, type HostHealthScenario } from './host-health-fixtures';
import { syncSettingsControls } from './settings-controls';

type Scenario = HostHealthScenario | 'loading' | 'failed' | 'stale';

const DEMO_ID = 'stats-this-mac';
const DEFAULT_SCENARIO: Scenario = 'normal';
const SCENARIO_CHOICES: ReadonlyArray<{ value: Scenario; label: string }> = [
  { value: 'normal', label: 'All Normal' },
  { value: 'crossed', label: 'Disk, CPU, and Network Crossed' },
  { value: 'unsupported', label: 'Unsupported Platform' },
  { value: 'disks', label: 'Several Disks and a New One' },
  { value: 'long-process', label: 'Long Top Process Name' },
  { value: 'growth-measured', label: 'Largest Growth Measured' },
  { value: 'growth-partial', label: 'Largest Growth, Partial Walk' },
  { value: 'growth-none', label: 'No Growth Measured Yet' },
  { value: 'loading', label: 'Loading' },
  { value: 'failed', label: 'First Read Failed' },
  { value: 'stale', label: 'Stale Snapshot' },
];

/** HS2-XF6W6M: an explicit catalog link seeds this entry without changing navigation or settings persistence. */
export function initialStatsThisMacScenario(search: string): Scenario {
  const params = new URLSearchParams(search);
  const components = params.getAll('component');
  const scenarios = params.getAll('scenario');
  if (components.length !== 1 || components[0] !== DEMO_ID || scenarios.length !== 1) return DEFAULT_SCENARIO;
  return SCENARIO_CHOICES.find(({ value }) => value === scenarios[0])?.value ?? DEFAULT_SCENARIO;
}

export const statsThisMacSettings = {
  scenario: signal(initialStatsThisMacScenario(typeof location === 'undefined' ? '' : location.search)),
};

export function resetStatsThisMacDemo(root?: ParentNode): void {
  statsThisMacSettings.scenario.value = DEFAULT_SCENARIO;
  if (root) syncSettingsControls(root, DEMO_ID, { values: { scenario: DEFAULT_SCENARIO } });
}

function demoState(scenario: Scenario): HostHealthResourceState {
  if (scenario === 'loading') return { loading: true };
  if (scenario === 'failed') return { loading: false, error: 'The server did not answer.' };
  if (scenario === 'stale')
    return { snapshot: hostHealthFixture('normal'), loading: false, error: 'The server did not answer.' };
  return { snapshot: hostHealthFixture(scenario), loading: false };
}

/** The server host's cards for each health scenario (HS2-NS0AYR). */
export function StatsThisMacDemo() {
  return (
    <CatalogExampleStack>
      <CatalogExample
        label="This Mac"
        note="Cards tint only after a threshold is crossed; network and thermal appear only while degraded. Unsupported signals say so."
        viewport={{ width: 'full' }}
      >
        {StatsThisMac({ state: demoState(statsThisMacSettings.scenario.value) })}
      </CatalogExample>
    </CatalogExampleStack>
  );
}

export function StatsThisMacSettings() {
  return (
    <DemoSettingsForm settings={DEMO_ID}>
      <Select name="scenario" label="Scenario" value={statsThisMacSettings.scenario.value} choices={SCENARIO_CHOICES} />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

function wireStatsThisMacDemo(root: HTMLElement): () => void {
  const listeners = createScope();
  listeners.add(
    delegate(root, 'change', '[data-settings="stats-this-mac"] [name]', (_event, target) => {
      const control = target as FormControl;
      if (control.getAttribute('name') === 'scenario') statsThisMacSettings.scenario.value = control.value as Scenario;
    }),
  );
  return () => {
    listeners.dispose();
  };
}

export const demoModule: DemoModule = {
  entries: {
    [DEMO_ID]: {
      catalogExamples: true,
      stackWidth: 'full',
      Demo: StatsThisMacDemo,
      Settings: StatsThisMacSettings,
      reset: resetStatsThisMacDemo,
    },
  },
  wire: wireStatsThisMacDemo,
};
