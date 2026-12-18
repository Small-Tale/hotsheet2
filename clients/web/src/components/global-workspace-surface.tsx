import '@kerfjs/ui/layout.css';

import { Pane } from '@kerfjs/ui/pane';
import { Text } from '@kerfjs/ui/text';

import { featureOn } from '../feature-areas';
import { ConfidenceCalibration, type ConfidenceCalibrationState } from './confidence-calibration';
import { PhaseReport, type PhaseReportState } from './phase-report';
import { type CompactionPreviewState, RepositorySize, type RepositorySizeState } from './repository-size';
import { StatsDashboard, type StatsDashboardProps } from './stats-dashboard';
import { StatsOvernight, type StatsOvernightProps } from './stats-overnight';
import { StatsRightNow, type StatsRightNowProps } from './stats-right-now';
import { StatsThisMac, type StatsThisMacProps } from './stats-this-mac';
import { SystemsView, type SystemsViewProps } from './systems-view';
import { TerminalDashboard, type TerminalDashboardProps } from './terminal-dashboard';

export type GlobalWorkspaceSurfaceProps =
  | { kind: 'terminals'; dashboard: TerminalDashboardProps }
  /** The Systems screen's selected machine (HS2-DR0ZSQ). */
  | { kind: 'systems'; systems: SystemsViewProps }
  | {
      kind: 'stats';
      projectName?: string;
      analytics: StatsDashboardProps['projects'];
      /** Live glance numbers above the ticket flow (HS2-ERTNJ7). */
      rightNow?: StatsRightNowProps;
      /**
       * The host health sections (HS2-NS0AYR): one machine when scoped to a project (its own server,
       * HS2-0TRWE1); for all projects this server, then each remote server with an open tab (HS2-2396Q3).
       */
      hosts?: StatsThisMacProps[];
      /** The Overnight swimlanes (HS2-9AN4DN). */
      overnight?: StatsOvernightProps;
      calibration?: ConfidenceCalibrationState;
      /** Per-phase durations of completed tickets (HS2-QYXMM7). */
      phaseReport?: PhaseReportState;
      /** Git object and attachment sizes against GitHub's limits (HS2-QF44T7). */
      repositorySize?: RepositorySizeState;
      compaction?: CompactionPreviewState;
    };

export function GlobalWorkspaceSurface(props: GlobalWorkspaceSurfaceProps) {
  if (props.kind === 'terminals') return <TerminalDashboard {...props.dashboard} />;
  if (props.kind === 'systems') return <SystemsView {...props.systems} />;
  if (props.projectName)
    return (
      // Per-project statistics (HS2-Q1WCCY): Kerf's Pane owns the scroll and outer inset, and a
      // layout content stack separates the title from the report (HS2-3V3JY6).
      <Pane element="section" label={`${props.projectName} Project Statistics`} deepInset>
        <div class="kui-content">
          <Text variant="h1" size="xlarge" flush>
            {props.projectName} project statistics
          </Text>
          {props.rightNow && <StatsRightNow {...props.rightNow} />}
          {props.overnight && <StatsOvernight {...props.overnight} />}
          {props.hosts?.map((host) => (
            <StatsThisMac {...host} />
          ))}
          <StatsDashboard projects={props.analytics} />
          {featureOn('confidence') && <ConfidenceCalibration state={props.calibration ?? { status: 'loading' }} />}
          <PhaseReport state={props.phaseReport ?? { range: {}, status: 'loading' }} />
          <RepositorySize state={props.repositorySize ?? { status: 'loading' }} compaction={props.compaction} />
        </div>
      </Pane>
    );
  return (
    <Pane element="section" label="Cross-Project Stats" deepInset>
      <div class="kui-content">
        <Text variant="h1" size="xlarge" flush>
          Cross-project statistics
        </Text>
        {props.rightNow && <StatsRightNow {...props.rightNow} />}
        {props.overnight && <StatsOvernight {...props.overnight} />}
        {props.hosts?.map((host) => (
          <StatsThisMac {...host} />
        ))}
        <StatsDashboard projects={props.analytics} crossProject />
      </div>
    </Pane>
  );
}
