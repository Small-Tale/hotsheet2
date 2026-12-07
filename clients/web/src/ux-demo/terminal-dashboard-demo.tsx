import { CatalogExample } from '@kerfjs/ui/catalog';

import { TerminalDashboard } from '../components/terminal-dashboard';
import type { DemoModule } from './demo-module';
import {
  terminalDashboardContextMenu,
  terminalDashboardFeedbackChosen,
  terminalDashboardHaltCleared,
} from './terminal-components-demo';

export function TerminalDashboardDemo() {
  return (
    <>
      <CatalogExample
        label="Interactive"
        viewport={{ width: 'full', height: 'app', frame: 'solid', overflow: 'hidden' }}
      >
        <TerminalDashboard
          groups={[
            {
              projectId: 'demo',
              projectName: 'Demo project',
              sessions: [
                {
                  id: 'shell',
                  projectId: 'demo',
                  projectName: 'Demo project',
                  title: 'Development',
                  tool: 'codex',
                  ai_connection: { agent: 'codex', at: '2026-10-05T08:00:00Z' },
                  last_hook_report: {
                    agent: 'codex',
                    at: '2026-10-05T08:00:00Z',
                    source: 'session_start',
                  },
                  mcp_connected: true,
                  feedback_primary: terminalDashboardFeedbackChosen.value === undefined,
                  aiConnection: 'connected',
                  alive: true,
                  busy: true,
                  cwd: '/work/demo',
                  progress: 68,
                  scrollback: 'npm run dev\nready on http://127.0.0.1',
                },
                {
                  id: 'tests',
                  projectId: 'demo',
                  projectName: 'Demo project',
                  title: 'Tests',
                  kind: 'ai',
                  tool: 'codex',
                  aiConnection: 'missing',
                  alive: true,
                  busy: false,
                  cwd: '/work/demo',
                  scrollback: '42 tests passed\nwaiting for changes',
                },
                {
                  id: 'mcp-missing',
                  projectId: 'demo',
                  projectName: 'Demo project',
                  title: 'Review',
                  kind: 'ai',
                  tool: 'claude',
                  ai_connection: { agent: 'claude', at: '2026-10-05T08:00:00Z' },
                  mcp_connected: false,
                  // HS2-H3S7YQ: an eligible session the tile menu can choose for feedback notifications.
                  feedback_eligible: true,
                  feedback_primary: terminalDashboardFeedbackChosen.value === 'mcp-missing',
                  feedback_primary_chosen: terminalDashboardFeedbackChosen.value === 'mcp-missing',
                  aiConnection: 'mcp_missing',
                  alive: true,
                  busy: false,
                  cwd: '/work/demo',
                  scrollback: 'Reviewing the diff',
                },
                {
                  id: 'halted',
                  projectId: 'demo',
                  projectName: 'Demo project',
                  title: 'Halted AI',
                  tool: 'claude',
                  alive: true,
                  busy: false,
                  aiConnection: 'connected',
                  halt: terminalDashboardHaltCleared.value
                    ? undefined
                    : {
                        error_type: 'overloaded',
                        message: 'Selected model is at capacity.',
                        at: '2026-10-05T08:00:00Z',
                      },
                  scrollback: 'Selected model is at capacity.',
                },
              ],
              chats: [
                {
                  id: 'chat:review',
                  projectId: 'demo',
                  projectName: 'Demo project',
                  name: 'Review chat',
                  tool: 'Codex',
                  busy: true,
                  summary: 'Reviewing the latest workspace changes and test results.',
                },
              ],
            },
          ]}
          width={900}
          height={560}
          fitAcross={3}
          fitHigh={3}
          contextMenu={terminalDashboardContextMenu.value}
        />
      </CatalogExample>
      <TerminalDashboardStates />
      <OrchestratorCaptionsDemo />
    </>
  );
}

/**
 * Orchestrator tiles too narrow for their whole caption: the role or run suffix stays whole and the
 * head collapses to an ellipsis (HS2-4BY5TT, Kerf KF-0VGEKH suffix priority).
 */
function OrchestratorCaptionsDemo() {
  const orchestrator = {
      checkout_id: 'demo-checkout',
      operation_id: 'demo-op',
      project: 'Release train',
      owner: 'orchestrator' as const,
      paused: false,
    },
    session = (id: string, title: string) => ({
      id,
      projectId: 'demo-captions',
      projectName: 'Demo project',
      title,
      kind: 'ai' as const,
      tool: 'claude',
      alive: true,
      busy: false,
      orchestrator,
      scrollback: 'Waiting for the dispatcher',
    });
  return (
    <CatalogExample
      label="Orchestrator Captions, Narrow Tiles"
      viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}
    >
      <div style="height: 200px" data-demo-orchestrator-captions="">
        <TerminalDashboard
          groups={[
            {
              projectId: 'demo-captions',
              projectName: 'Demo project',
              sessions: [
                session('integrator', 'Release train: integrator'),
                session('run', 'Release train: run Q69G5FB0'),
                session('dispatcher', 'Release train: dispatcher'),
              ],
            },
          ]}
          width={480}
          height={200}
          fitAcross={3}
          fitHigh={3}
          layoutMode="drawer"
        />
      </div>
    </CatalogExample>
  );
}

/** The dashboard's empty, loading, and message states, including a short drawer grid (HS2-1Q6GER). */
function TerminalDashboardStates() {
  const state = (props: Partial<Parameters<typeof TerminalDashboard>[0]>, height: number) => (
    <TerminalDashboard groups={[]} width={640} height={height} fitAcross={3} fitHigh={3} {...props} />
  );
  return (
    <>
      <CatalogExample label="Empty" viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}>
        <div style="height: 240px">{state({}, 240)}</div>
      </CatalogExample>
      <CatalogExample label="Loading" viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}>
        <div style="height: 240px">{state({ loading: true }, 240)}</div>
      </CatalogExample>
      <CatalogExample label="Message" viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}>
        <div style="height: 240px">{state({ message: 'Terminals are unavailable on this device.' }, 240)}</div>
      </CatalogExample>
      <CatalogExample label="Empty, Short Drawer" viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}>
        <div style="height: 100px">{state({ layoutMode: 'drawer' }, 100)}</div>
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from terminal-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'terminal-dashboard': { catalogExamples: true, Demo: TerminalDashboardDemo },
  },
};
