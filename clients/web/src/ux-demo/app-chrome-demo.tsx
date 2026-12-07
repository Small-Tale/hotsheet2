import { CatalogExample } from '@kerfjs/ui/catalog';
import { FloatingToolbar } from '@kerfjs/ui/floating-toolbar';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { TabBar } from '@kerfjs/ui/tab-bar';
import { TabBarItem } from '@kerfjs/ui/tab-bar-item';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';
import { Activity, FolderGit2, Minus, Plus, Terminal } from 'lucide';

import { AppEmptyState } from '../components/app-empty-state';
import { AppError } from '../components/app-error';
import { AppMessageState } from '../components/app-message-state';
import { ClientUpdateNoticeBanner } from '../components/client-update-notice-banner';
import { CodexHooksNoticeBanner } from '../components/codex-hooks-notice-banner';
import { CodexInstructionBudgetBanner } from '../components/codex-instruction-budget-banner';
import { ProjectOpeningState } from '../components/project-opening-state';
import { ProjectRestoreState } from '../components/project-restore-state';
import { ProjectSetupWarningBanner } from '../components/project-setup-warning-banner';
import { RemoteApprovalReminderBanner } from '../components/remote-approval-reminder-banner';
import { RemoteProjectPlaceholder } from '../components/remote-project-placeholder';
import { RemoteReconnectingBanner } from '../components/remote-reconnecting-banner';
import { ServerBuildNoticeBanner } from '../components/server-build-notice-banner';
import { ShellBanner } from '../components/shell-banner';
import { SourceStaleNoticeBanner } from '../components/source-stale-notice-banner';
import { TicketPageMore } from '../components/ticket-page-more';
import type { DemoModule } from './demo-module';

export const appErrorDemoVisible = signal(true);

export function FloatingToolbarDemo() {
  return (
    <CatalogExample
      label="Over Content"
      note="Floating controls remain available over scrolling content without joining the page toolbar."
      viewport={{
        width: 'full',
        minHeight: 'short',
        surface: 'lowered',
        tokens: { '--kui-color-neutral-fill-normal': 'var(--hs-floating-control-surface)' },
      }}
    >
      <FloatingToolbar label="Preview Zoom Controls" position="bottom-end">
        <ToolbarControlGroup>
          <button type="button" aria-label="Zoom Out">
            <LucideIcon icon={Minus} name="minus" />
          </button>
          <button type="button" aria-label="Zoom In">
            <LucideIcon icon={Plus} name="plus" />
          </button>
        </ToolbarControlGroup>
      </FloatingToolbar>
    </CatalogExample>
  );
}

export function AppTabDemo() {
  return (
    <CatalogExample
      label="Project and Terminal Tabs"
      viewport={{ width: 'full', layout: 'flex', frame: 'solid', surface: 'lowered' }}
    >
      <TabBar id="app-tab-demo" label="Shared Application Tab Demo">
        <TabBarItem
          id="project"
          name="Project tab"
          selected
          nameOverflow="visible"
          rootAttributes={{ 'data-tab-kind': 'project', 'data-project-id': 'project' }}
          leading={<LucideIcon icon={FolderGit2} name="folder-git-2" />}
        />
        <TabBarItem
          id="terminal"
          name="Terminal tab"
          className="terminal-tab"
          rootAttributes={{ 'data-tab-kind': 'terminal', 'data-terminal-id': 'terminal' }}
          leading={<LucideIcon icon={Terminal} name="terminal" />}
          trailing={
            <span aria-label="Busy">
              <LucideIcon icon={Activity} name="activity" />
            </span>
          }
        />
      </TabBar>
    </CatalogExample>
  );
}

export function CodexHooksNoticeBannerDemo() {
  return (
    <CatalogExample label="Default">
      <CodexHooksNoticeBanner path=".codex/hooks.json" />
    </CatalogExample>
  );
}

/** A user's own Codex instruction budget below what the project's instructions need (HS2-XQPB6Q). */
export function CodexInstructionBudgetBannerDemo() {
  return (
    <CatalogExample label="Budget Below Instructions">
      <CodexInstructionBudgetBanner notice={{ path: '.codex/config.toml', value: 40000, needed: 59768 }} />
    </CatalogExample>
  );
}

export function ProjectSetupWarningBannerDemo() {
  return (
    <CatalogExample label="Default">
      <ProjectSetupWarningBanner detail="The development Hot Sheet CLI does not match the current setup templates and may overwrite newer project guidance. Run cargo build -p hotsheet-cli, then reopen the project. No setup files were changed." />
    </CatalogExample>
  );
}

/** The remembered remote tab's workspace while it opens and while its server does not answer (HS2-EJ5K09, HS2-WNK73S). */
export function RemoteProjectPlaceholderDemo() {
  return (
    <>
      <CatalogExample label="Loading">
        <RemoteProjectPlaceholder projectId="remote:demo-loading" name="Studio · alpha" phase="loading" />
      </CatalogExample>
      <CatalogExample label="Reconnecting">
        <RemoteProjectPlaceholder projectId="remote:demo-waiting" name="Studio · alpha" phase="reconnecting" />
      </CatalogExample>
      <CatalogExample label="Expired">
        <RemoteProjectPlaceholder
          projectId="remote:demo-expired"
          name="Studio · alpha"
          phase="expired"
          bindingId="demo-binding"
        />
      </CatalogExample>
      <CatalogExample label="Renewal Requested">
        <RemoteProjectPlaceholder
          projectId="remote:demo-requested"
          name="Studio · alpha"
          phase="expired"
          bindingId="demo-binding"
          renewalRequested
        />
      </CatalogExample>
      <CatalogExample label="Revoked">
        <RemoteProjectPlaceholder
          projectId="remote:demo-revoked"
          name="Studio · alpha"
          phase="revoked"
          bindingId="demo-binding"
        />
      </CatalogExample>
      <CatalogExample label="Other Failure">
        <RemoteProjectPlaceholder
          projectId="remote:demo-error"
          name="Studio · alpha"
          phase="reconnecting"
          error="The remote server’s certificate is not trusted."
        />
      </CatalogExample>
      <CatalogExample label="Retrying">
        <RemoteProjectPlaceholder
          projectId="remote:demo-retrying"
          name="Studio · alpha"
          phase="reconnecting"
          connecting
        />
      </CatalogExample>
    </>
  );
}

/** A remote approval nearing its 90-day limit, before and after Renew (HS2-4B0KSD). */
export function RemoteApprovalReminderBannerDemo() {
  return (
    <>
      <CatalogExample label="Reminder">
        <RemoteApprovalReminderBanner
          reminder={{ scope: 'demo-binding', name: 'Studio', day: 65, daysLeft: 25, requested: false }}
        />
      </CatalogExample>
      <CatalogExample label="Renewal Requested">
        <RemoteApprovalReminderBanner
          reminder={{ scope: 'browser', name: 'this browser', day: 89, daysLeft: 1, requested: true }}
        />
      </CatalogExample>
    </>
  );
}

export function RemoteReconnectingBannerDemo() {
  return (
    <CatalogExample label="Default">
      <RemoteReconnectingBanner host="studio" />
    </CatalogExample>
  );
}

export function ServerBuildNoticeBannerDemo() {
  return (
    <CatalogExample label="Busy Server">
      <ServerBuildNoticeBanner detail="The Hot Sheet server running on this machine was started by another host or build and does not match the build this host selected. It is busy with active work; this host will restart it onto its own build when the work finishes. The project stays usable meanwhile." />
    </CatalogExample>
  );
}

export function SourceStaleNoticeBannerDemo() {
  return (
    <CatalogExample label="Newer Local Source">
      <SourceStaleNoticeBanner />
    </CatalogExample>
  );
}

export function ClientUpdateNoticeBannerDemo() {
  return (
    <CatalogExample label="Newer Client Available">
      <ClientUpdateNoticeBanner />
    </CatalogExample>
  );
}

export function ShellBannerDemo() {
  return (
    <>
      <CatalogExample label="Info with Trailing Action">
        <ShellBanner
          component="shell-banner-demo"
          tone="info"
          title="Information strip"
          detail="Info tone with a trailing action."
          action={<button type="button">Action</button>}
        />
      </CatalogExample>
      <CatalogExample label="Success with Action Below">
        <ShellBanner
          component="shell-banner-demo"
          tone="success"
          title="Success strip"
          detail="Success tone with the action below the copy."
          actionPlacement="below"
          action={<button type="button">Dismiss</button>}
        />
      </CatalogExample>
      <CatalogExample label="Warning Without Action">
        <ShellBanner
          component="shell-banner-demo"
          tone="warning"
          title="Warning strip"
          detail="Warning tone, no action."
        />
      </CatalogExample>
    </>
  );
}

export function TicketPageMoreDemo() {
  return (
    <>
      <CatalogExample label="More Available">
        <TicketPageMore />
      </CatalogExample>
      <CatalogExample label="Loading">
        <TicketPageMore loading />
      </CatalogExample>
    </>
  );
}

export function AppEmptyStateDemo() {
  return (
    <>
      <CatalogExample label="No Project Open">
        <AppEmptyState />
      </CatalogExample>
      <CatalogExample label="Restoring">
        <ProjectRestoreState />
      </CatalogExample>
      <CatalogExample label="Opening Project">
        <ProjectOpeningState name="alpha" />
      </CatalogExample>
      <CatalogExample label="Message">
        <AppMessageState title="Project unavailable" message="Open another project to continue working." />
      </CatalogExample>
    </>
  );
}

export function AppErrorDemo() {
  return (
    <CatalogExample label="Interactive">
      <button type="button" data-app-error-demo-show>
        Show Error
      </button>
      {appErrorDemoVisible.value && <AppError message="The project could not be opened. Try again." />}
    </CatalogExample>
  );
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireAppChromeDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  demoListeners.add(
    delegate(root, 'click', '[data-app-error-demo-show]', () => {
      appErrorDemoVisible.value = true;
    }),
  );
  demoListeners.add(
    delegate(root, 'click', '[data-component="app-error"] [data-action="dismiss-app-error"]', () => {
      appErrorDemoVisible.value = false;
    }),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The catalog entries this file renders: small application chrome and feedback surfaces (HS2-HMVBZW). */
export const demoModule: DemoModule = {
  entries: {
    'floating-toolbar': { catalogExamples: true, Demo: FloatingToolbarDemo },
    'tab-bar-item': { catalogExamples: true, Demo: AppTabDemo },
    'codex-hooks-notice-banner': { catalogExamples: true, Demo: CodexHooksNoticeBannerDemo },
    'codex-instruction-budget-banner': { catalogExamples: true, Demo: CodexInstructionBudgetBannerDemo },
    'shell-banner': { catalogExamples: true, Demo: ShellBannerDemo },
    'project-setup-warning-banner': { catalogExamples: true, Demo: ProjectSetupWarningBannerDemo },
    'remote-project-placeholder': { catalogExamples: true, Demo: RemoteProjectPlaceholderDemo },
    'remote-approval-reminder-banner': { catalogExamples: true, Demo: RemoteApprovalReminderBannerDemo },
    'remote-reconnecting-banner': { catalogExamples: true, Demo: RemoteReconnectingBannerDemo },
    'server-build-notice-banner': { catalogExamples: true, Demo: ServerBuildNoticeBannerDemo },
    'source-stale-notice-banner': { catalogExamples: true, Demo: SourceStaleNoticeBannerDemo },
    'client-update-notice-banner': { catalogExamples: true, Demo: ClientUpdateNoticeBannerDemo },
    'ticket-page-more': { catalogExamples: true, Demo: TicketPageMoreDemo },
    'app-empty-state': { catalogExamples: true, Demo: AppEmptyStateDemo },
    'app-error': { catalogExamples: true, Demo: AppErrorDemo },
  },
  wire: wireAppChromeDemo,
};
