import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select, type SelectChoice } from '@kerfjs/ui/select';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { PhaseReport as PhaseReportData } from '../api';
import { PhaseReport, type PhaseReportState } from '../components/phase-report';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { syncSettingsControls } from './settings-controls';

const MINUTE = 60_000;
const distribution = (median: number, p75: number, p90: number) => ({
  median_ms: median * MINUTE,
  p75_ms: p75 * MINUTE,
  p90_ms: p90 * MINUTE,
  total_ms: (median + p75 + p90) * MINUTE,
});

/** A deterministic report over every started phase, spanning seconds, minutes and hours. */
const PHASE_REPORT_FIXTURE: PhaseReportData = {
  since: '2026-12-01T00:00:00Z',
  until: '2026-12-16T00:00:00Z',
  completed_tickets: 24,
  tickets_with_phases: 21,
  phases: [
    {
      phase: 'analyzing',
      label: 'Analyzing',
      tickets: 21,
      wall: distribution(6, 11, 19),
      active: distribution(5, 9, 15),
    },
    {
      phase: 'planning',
      label: 'Planning',
      tickets: 18,
      wall: distribution(0.5, 2, 4),
      active: distribution(0.5, 1.5, 3),
    },
    {
      phase: 'working',
      label: 'Working',
      tickets: 21,
      wall: distribution(48, 95, 190),
      active: distribution(41, 80, 150),
    },
    {
      phase: 'initial_testing',
      label: 'Initial testing',
      tickets: 20,
      wall: distribution(14, 22, 31),
      active: distribution(13, 20, 28),
    },
    {
      phase: 'integrating',
      label: 'Integrating',
      tickets: 19,
      wall: distribution(3, 6, 9),
      active: distribution(3, 5, 8),
    },
    {
      phase: 'final_testing',
      label: 'Final testing',
      tickets: 19,
      wall: distribution(62, 140, 410),
      active: distribution(0, 0, 2),
    },
  ],
};

const STATE_CHOICES: SelectChoice[] = [
  { value: 'ready', label: 'Report' },
  { value: 'empty', label: 'No Phase History' },
  { value: 'loading', label: 'Loading' },
  { value: 'error', label: 'Error' },
];

export const phaseReportSettings = { state: signal<string>('ready') };

export function phaseReportDemoState(name: string): PhaseReportState {
  const range = { from: '2026-12-01', to: '2026-12-15' };
  if (name === 'loading') return { range, status: 'loading' };
  if (name === 'error') return { range, status: 'error', message: 'since: expected YYYY-MM-DD or RFC 3339, got 12/01' };
  if (name === 'empty')
    return { range: {}, status: 'ready', report: { completed_tickets: 0, tickets_with_phases: 0, phases: [] } };
  return { range, status: 'ready', report: PHASE_REPORT_FIXTURE };
}

export function resetPhaseReportDemo(root?: ParentNode): void {
  phaseReportSettings.state.value = 'ready';
  if (root) syncSettingsControls(root, 'phase-report', { values: { state: phaseReportSettings.state.value } });
}

export function PhaseReportDemo() {
  return (
    <CatalogExample
      label="Interactive"
      note="Shown in a project's statistics view. From and To are inclusive UTC days; blank is open-ended."
      viewport={{ width: 'full' }}
    >
      {PhaseReport({ state: phaseReportDemoState(phaseReportSettings.state.value) })}
    </CatalogExample>
  );
}

export function PhaseReportSettings() {
  return (
    <DemoSettingsForm settings="phase-report">
      <Select name="state" label="State" value={phaseReportSettings.state.value} choices={STATE_CHOICES} />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** Install this file's demo interactions on the catalog root (HS2-QYXMM7). */
function wirePhaseReportDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  demoListeners.add(
    delegate(root, 'change', '[data-settings="phase-report"] [name]', (_event, target) => {
      const control = target as FormControl;
      if (control.getAttribute('name') === 'state') phaseReportSettings.state.value = control.value;
    }),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The catalog entries this file renders (HS2-QYXMM7). */
export const demoModule: DemoModule = {
  entries: {
    'phase-report': {
      catalogExamples: true,
      Demo: PhaseReportDemo,
      Settings: PhaseReportSettings,
      reset: resetPhaseReportDemo,
    },
  },
  wire: wirePhaseReportDemo,
};
