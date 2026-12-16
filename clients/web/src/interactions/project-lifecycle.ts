import { delegate, delegateCapture, type Signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { dismissClientUpdateNotice } from '../client-update-notice';
import { type ExternalProviderKind } from '../components/provider-setup-form';
import { coalescedDraft } from '../draft-input-coalescing';
import { PROJECT_LIFECYCLE_ACTIONS, PROJECT_LIFECYCLE_TARGETS } from '../interaction-attrs/project-lifecycle';
import { errorText } from '../json-value';
import { dismissMcpLaunchNotices, mcpLaunchNoticeKey } from '../mcp-launch-notices';
import { type MigrationJobClient } from '../migration-job-client';
import { type MigrationJob } from '../migration-progress';
import { dismissStaleSourceNotice } from '../source-stale-notice';
import { dismissHs1CleanupPrompt, dismissHs1MigrationPrompt } from '../workspace-session';
import { data } from './dom';
import { type Project, type UnhealthyServerRecovery } from './types';

/** Live application bindings used by this handler group. */
export interface ProjectLifecycleInteractionsDependencies {
  readonly openProjectPicker: (localFlow?: 'form' | 'native') => void;
  readonly chooseLocalProject: () => void;
  readonly chooseDesktopRemoteProject: () => Promise<void>;
  readonly beginDesktopRemotePair: (form: HTMLFormElement) => Promise<void>;
  readonly chooseDesktopRemoteBundle: () => Promise<void>;
  readonly clearDesktopRemoteBundle: () => void;
  readonly updateDesktopRemoteDraft: (form: HTMLFormElement) => void;
  readonly closeDesktopRemoteDialog: () => void;
  readonly finishDesktopRemotePair: () => Promise<void>;
  readonly discoverDesktopRemoteServer: (id: string) => Promise<void>;
  readonly editDesktopRemoteServer: (id: string) => void;
  readonly showDesktopRemoteForm: () => void;
  readonly cancelDesktopRemoteForm: () => void;
  readonly openDesktopRemoteCheckout: (checkoutId: string) => Promise<void>;
  readonly removeDesktopRemoteServer: (id: string, revision: number) => Promise<void>;
  readonly projectSourceChoiceOpen: Signal<boolean>;
  readonly openRemoteProjectDialog: () => Promise<void>;
  readonly chooseAndOpenProject: () => Promise<void>;
  readonly unhealthyServerRecovery: Signal<UnhealthyServerRecovery | undefined>;
  readonly projectDialogOpen: Signal<boolean>;
  readonly openRemoteCheckout: (root: string) => Promise<void>;
  readonly remoteProjectDialogOpen: Signal<boolean>;
  readonly importHs1Project: (form: HTMLFormElement) => Promise<void>;
  readonly chooseHs1TicketStore: () => Promise<void>;
  readonly hs1MigrationProject: Signal<Project | undefined>;
  readonly hs1MigrationBusy: Signal<boolean>;
  readonly hs1SourceIdentity: (value: Project) => string;
  readonly project: () => Project | undefined;
  readonly migrationJobDetails: Signal<Record<string, boolean>>;
  readonly migrationJobs: MigrationJobClient;
  readonly migrationConnectionErrors: Signal<Record<string, string>>;
  readonly migrationJobsByRoot: Signal<Partial<Record<string, MigrationJob>>>;
  readonly ticketSourceSetupProject: Signal<Project | undefined>;
  readonly createdGitTicketStore: Signal<string>;
  readonly ticketSourceSetupNavigation: Signal<'none' | 'push' | 'pop'>;
  readonly removeOldHs1Data: () => Promise<void>;
  readonly projects: Signal<Project[]>;
  readonly providerSetupKind: Signal<ExternalProviderKind | undefined>;
  readonly providerEditingId: Signal<string | undefined>;
  readonly providerSettingsError: Signal<string>;
  readonly ticketSourceRemoteError: Signal<string>;
  readonly connectCreatedGitRemote: (form: HTMLFormElement) => Promise<void>;
  readonly relinkProjectGitSource: (form: HTMLFormElement) => Promise<void>;
  /** Save the edited Git source's ticket prefix (HS2-8QJ6W3). */
  readonly setProjectGitTicketPrefix: (form: HTMLFormElement) => Promise<void>;
  readonly createProjectGitSource: (mode?: 'default' | 'custom' | 'existing') => Promise<void>;
  readonly chooseProjectPath: (button: Element) => Promise<void>;
  readonly recoverUnhealthyProjectServer: () => Promise<void>;
  readonly previewRepositoryCompaction: (source: string) => Promise<void>;
  readonly executeRepositoryCompaction: (form: HTMLFormElement) => Promise<void>;
  /** Reload the Statistics phase report for new From/To days (HS2-QYXMM7). */
  readonly setPhaseReportRange: (range: { from?: string; to?: string }) => void;
  /** Flush unsaved edits through the page-hide path, then reload into the newer client (HS2-KPJWBK). */
  readonly reloadForClientUpdate: () => Promise<void>;
}

/** Register this group only when the application wiring owner invokes it. */
export function wireProjectLifecycleInteractions(dependencies: ProjectLifecycleInteractionsDependencies) {
  const lifetime = createScope();
  // The address and device name keep the live text; the dialog draft, which re-renders the app,
  // catches up at a typing pause, focus loss or submit (HS2-VX4PW6). Pairing reads the form itself.
  const desktopRemoteDraftInput = coalescedDraft<HTMLFormElement>((form) => {
    updateDesktopRemoteDraft(form);
  });
  lifetime.add(() => {
    desktopRemoteDraftInput.cancel();
  });
  const {
    openProjectPicker,
    chooseLocalProject,
    chooseDesktopRemoteProject,
    beginDesktopRemotePair,
    chooseDesktopRemoteBundle,
    clearDesktopRemoteBundle,
    updateDesktopRemoteDraft,
    closeDesktopRemoteDialog,
    finishDesktopRemotePair,
    discoverDesktopRemoteServer,
    editDesktopRemoteServer,
    showDesktopRemoteForm,
    cancelDesktopRemoteForm,
    openDesktopRemoteCheckout,
    removeDesktopRemoteServer,
    projectSourceChoiceOpen,
    unhealthyServerRecovery,
    projectDialogOpen,
    openRemoteCheckout,
    remoteProjectDialogOpen,
    importHs1Project,
    chooseHs1TicketStore,
    hs1MigrationProject,
    hs1MigrationBusy,
    hs1SourceIdentity,
    project,
    migrationJobDetails,
    migrationJobs,
    migrationConnectionErrors,
    migrationJobsByRoot,
    ticketSourceSetupProject,
    createdGitTicketStore,
    ticketSourceSetupNavigation,
    removeOldHs1Data,
    projects,
    providerSetupKind,
    providerEditingId,
    providerSettingsError,
    ticketSourceRemoteError,
    connectCreatedGitRemote,
    relinkProjectGitSource,
    setProjectGitTicketPrefix,
    createProjectGitSource,
    chooseProjectPath,
    recoverUnhealthyProjectServer,
    previewRepositoryCompaction,
    executeRepositoryCompaction,
    setPhaseReportRange,
    reloadForClientUpdate,
  } = dependencies;
  lifetime.add(
    delegate(document.body, 'change', PROJECT_LIFECYCLE_ACTIONS.setPhaseReportRange.selector, (_event, target) => {
      if (!(target instanceof HTMLFormElement)) return;
      const values = new FormData(target),
        day = (name: string) => {
          const value = values.get(name);
          return typeof value === 'string' && value ? value : undefined;
        };
      setPhaseReportRange({ from: day('from'), to: day('to') });
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.addProject.selector, () => {
      openProjectPicker();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.chooseLocalProject.selector, () => {
      chooseLocalProject();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.chooseDesktopRemoteProject.selector, () => {
      void chooseDesktopRemoteProject();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.cancelProjectSourceChoice.selector, () => {
      projectSourceChoiceOpen.value = false;
    }),
  );
  lifetime.add(
    delegate(document.body, 'kui-request-close', '[data-project-source-choice]', () => {
      projectSourceChoiceOpen.value = false;
    }),
  );
  lifetime.add(
    delegate(document.body, 'submit', PROJECT_LIFECYCLE_ACTIONS.beginDesktopRemotePair.selector, (event, target) => {
      event.preventDefault();
      desktopRemoteDraftInput.flush();
      void beginDesktopRemotePair(target as HTMLFormElement);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.chooseDesktopRemoteBundle.selector, () => {
      void chooseDesktopRemoteBundle();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.clearDesktopRemoteBundle.selector, () => {
      clearDesktopRemoteBundle();
    }),
  );
  lifetime.add(
    delegate(document.body, 'input', PROJECT_LIFECYCLE_TARGETS.desktopRemoteDraftField.selector, (_event, target) => {
      const form = target.closest('form');
      if (form) desktopRemoteDraftInput.schedule(form);
    }),
  );
  lifetime.add(
    delegate(document.body, 'focusout', PROJECT_LIFECYCLE_TARGETS.desktopRemoteDraftField.selector, () => {
      desktopRemoteDraftInput.flush();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.finishDesktopRemotePair.selector, () => {
      void finishDesktopRemotePair();
    }),
  );
  lifetime.add(
    delegate(
      document.body,
      'click',
      PROJECT_LIFECYCLE_ACTIONS.discoverDesktopRemoteServer.selector,
      (_event, target) => {
        const id = target.closest<HTMLElement>('[data-remote-id]')?.dataset.remoteId;
        if (id) void discoverDesktopRemoteServer(id);
      },
    ),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.openDesktopRemoteCheckout.selector, (_event, target) => {
      const id = target.closest<HTMLElement>('[data-checkout-id]')?.dataset.checkoutId;
      if (id) void openDesktopRemoteCheckout(id);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.editDesktopRemoteServer.selector, (_event, target) => {
      const id = target.closest<HTMLElement>('[data-remote-id]')?.dataset.remoteId;
      if (id) editDesktopRemoteServer(id);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.showDesktopRemoteForm.selector, () => {
      showDesktopRemoteForm();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.cancelDesktopRemoteForm.selector, () => {
      desktopRemoteDraftInput.cancel();
      cancelDesktopRemoteForm();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.removeDesktopRemoteServer.selector, (_event, target) => {
      const row = target.closest<HTMLElement>('[data-remote-id]');
      const id = row?.dataset.remoteId;
      const revision = Number(row?.dataset.revision);
      if (id && Number.isSafeInteger(revision)) void removeDesktopRemoteServer(id, revision);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.cancelDesktopRemoteDialog.selector, () => {
      desktopRemoteDraftInput.cancel();
      closeDesktopRemoteDialog();
    }),
  );
  lifetime.add(
    delegate(document.body, 'kui-request-close', '[data-desktop-remote-dialog]', () => {
      desktopRemoteDraftInput.cancel();
      closeDesktopRemoteDialog();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.chooseProject.selector, () => {
      openProjectPicker('native');
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.cancelOpenProject.selector, () => {
      unhealthyServerRecovery.value = undefined;
      projectDialogOpen.value = false;
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.openRemoteCheckout.selector, (_event, target) => {
      const root = data(target.closest<HTMLElement>('[data-checkout-root]')!).checkoutRoot;
      if (root) void openRemoteCheckout(root);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.cancelRemoteProject.selector, () => {
      remoteProjectDialogOpen.value = false;
    }),
  );
  lifetime.add(
    delegate(document.body, 'kui-request-close', '[data-remote-project-dialog]', () => {
      remoteProjectDialogOpen.value = false;
    }),
  );
  lifetime.add(
    delegate(document.body, 'kui-request-close', '[data-project-dialog]', () => {
      unhealthyServerRecovery.value = undefined;
      projectDialogOpen.value = false;
    }),
  );
  lifetime.add(
    delegate(document.body, 'submit', PROJECT_LIFECYCLE_ACTIONS.importHs1Project.selector, (event, target) => {
      event.preventDefault();
      void importHs1Project(target as HTMLFormElement);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.browseHs1TicketStore.selector, () => {
      void chooseHs1TicketStore();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.dismissHs1Migration.selector, () => {
      const target = hs1MigrationProject.value;
      if (!target || hs1MigrationBusy.value) return;
      dismissHs1MigrationPrompt(localStorage, target.id, hs1SourceIdentity(target));
      hs1MigrationProject.value = undefined;
    }),
  );
  // Close and Escape ask Kerf's DialogSurface to close (HS2-9HDSJB). An import in flight refuses (the
  // panel pulses); otherwise the prompt is dismissed in this turn, so the controlled-open pass closes it.
  lifetime.add(
    delegateCapture(
      document.body,
      'kui-request-close',
      PROJECT_LIFECYCLE_TARGETS.hs1MigrationDialog.selector,
      (event, dialog) => {
        if (event.target !== dialog) return;
        if (hs1MigrationBusy.value) {
          event.preventDefault();
          return;
        }
        const target = hs1MigrationProject.value;
        if (!target) return;
        dismissHs1MigrationPrompt(localStorage, target.id, hs1SourceIdentity(target));
        hs1MigrationProject.value = undefined;
      },
    ),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.openHs1Migration.selector, () => {
      const current = project();
      if (!current?.needsHs1Migration) return;
      // The controlled-open pass opens the Kerf DialogSurface after this render (HS2-9HDSJB).
      hs1MigrationProject.value = current;
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.migrationJobDetails.selector, () => {
      const root = project()?.root;
      if (root) migrationJobDetails.value = { ...migrationJobDetails.value, [root]: true };
    }),
  );
  // The details dialog's close button, Close, and Escape clear the open state in the same turn, so the
  // next render does not reopen it (HS2-EEBM4W, controlled-open.ts).
  lifetime.add(
    delegateCapture(
      document.body,
      'kui-request-close',
      PROJECT_LIFECYCLE_TARGETS.hs1JobDetailsDialog.selector,
      (event, target) => {
        if (event.target !== target) return;
        const root = project()?.root;
        if (root) migrationJobDetails.value = { ...migrationJobDetails.value, [root]: false };
      },
    ),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.reconnectMigrationJob.selector, () => {
      const root = project()?.root;
      if (root)
        void migrationJobs.join(root).catch((reason: unknown) => {
          migrationConnectionErrors.value = { ...migrationConnectionErrors.value, [root]: String(reason) };
        });
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.retryMigrationJob.selector, () => {
      const target = project(),
        job = target && migrationJobsByRoot.value[target.root];
      if (target && job)
        void migrationJobs
          .start({
            projectId: target.id,
            root: target.root,
            location: job.store,
            kind: job.kind,
            remote: job.remote,
            retryAttempt: job.attempt,
          })
          .catch((reason: unknown) => {
            migrationConnectionErrors.value = {
              ...migrationConnectionErrors.value,
              [target.root]: errorText(reason),
            };
          });
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.backupMigrationJob.selector, () => {
      const target = project(),
        job = target && migrationJobsByRoot.value[target.root];
      if (!target || !job || job.status === 'running' || (job.kind === 'import' && job.status !== 'succeeded')) return;
      ticketSourceSetupProject.value = target;
      createdGitTicketStore.value = job.store;
      ticketSourceSetupNavigation.value = 'push';
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.removeHs1Data.selector, () => {
      void removeOldHs1Data();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.dismissProjectSetupWarning.selector, () => {
      const current = project();
      if (!current) return;
      projects.value = projects.value.map((item) =>
        item.id === current.id ? { ...item, setupWarning: undefined } : item,
      );
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.dismissCodexHooksNotice.selector, () => {
      const current = project();
      if (!current) return;
      projects.value = projects.value.map((item) =>
        item.id === current.id ? { ...item, codexHooksChanged: undefined } : item,
      );
    }),
  );
  lifetime.add(
    // HS2-CATASJ: these conditions persist, so remember the dismissal for the project.
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.dismissMcpLaunchNotice.selector, (_event, target) => {
      const current = project(),
        key = data(target).notice;
      if (!current || !key) return;
      const dismissed = (current.mcpLaunchNotices ?? []).filter((notice) => mcpLaunchNoticeKey(notice) === key);
      dismissMcpLaunchNotices(localStorage, current.id, dismissed);
      projects.value = projects.value.map((item) =>
        item.id === current.id
          ? { ...item, mcpLaunchNotices: item.mcpLaunchNotices?.filter((notice) => mcpLaunchNoticeKey(notice) !== key) }
          : item,
      );
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.dismissCodexInstructionBudgetNotice.selector, () => {
      const current = project();
      if (!current) return;
      projects.value = projects.value.map((item) =>
        item.id === current.id ? { ...item, codexInstructionBudgetLow: undefined } : item,
      );
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.dismissServerBuildNotice.selector, () => {
      const current = project();
      if (!current) return;
      projects.value = projects.value.map((item) =>
        item.id === current.id ? { ...item, serverBuildNoticeDismissed: true } : item,
      );
    }),
  );
  lifetime.add(
    delegate(
      document.body,
      'click',
      PROJECT_LIFECYCLE_ACTIONS.previewRepositoryCompaction.selector,
      (_event, target) => {
        const source = data(target).source;
        if (source) void previewRepositoryCompaction(source);
      },
    ),
  );
  lifetime.add(
    delegate(
      document.body,
      'submit',
      PROJECT_LIFECYCLE_ACTIONS.executeRepositoryCompaction.selector,
      (event, target) => {
        event.preventDefault();
        if (target instanceof HTMLFormElement) void executeRepositoryCompaction(target);
      },
    ),
  );
  lifetime.add(
    // Dismissed for this open at the shown level; a higher level shows it again (HS2-P1GYWH).
    delegate(
      document.body,
      'click',
      PROJECT_LIFECYCLE_ACTIONS.dismissRepositorySizeWarning.selector,
      (_event, target) => {
        const current = project(),
          level = data(target).level;
        if (!current || (level !== 'warning' && level !== 'critical')) return;
        projects.value = projects.value.map((item) =>
          item.id === current.id ? { ...item, repositorySizeWarningDismissed: level } : item,
        );
      },
    ),
  );
  lifetime.add(
    // The newer-source notice remembers each dismissed build/source pair across project tabs (HS2-P54NS2).
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.dismissSourceStaleNotice.selector, () => {
      const compatibility = project()?.compatibility;
      if (compatibility) dismissStaleSourceNotice(compatibility);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.dismissHs1Cleanup.selector, () => {
      const current = project();
      if (!current) return;
      dismissHs1CleanupPrompt(localStorage, current.id, hs1SourceIdentity(current));
      projects.value = projects.value.map((item) =>
        item.id === current.id ? { ...item, hs1CleanupEligible: false, hs1RegistrationRepairAvailable: false } : item,
      );
    }),
  );
  function clearTicketSourceSetup() {
    ticketSourceSetupProject.value = undefined;
    providerSetupKind.value = undefined;
    providerEditingId.value = undefined;
    providerSettingsError.value = '';
    createdGitTicketStore.value = '';
    ticketSourceRemoteError.value = '';
  }
  // Close and Escape ask Kerf's DialogSurface to close; clearing the setup state in this turn keeps the
  // controlled-open pass from reopening it (HS2-9HDSJB).
  lifetime.add(
    delegateCapture(document.body, 'kui-request-close', '[data-ticket-source-setup-dialog]', (event, dialog) => {
      if (event.target !== dialog) return;
      clearTicketSourceSetup();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.dismissTicketSourceSetup.selector, () => {
      clearTicketSourceSetup();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.submitGitSourceRelink.selector, () =>
      document.querySelector<HTMLFormElement>('#git-source-relink-form')?.requestSubmit(),
    ),
  );
  lifetime.add(
    delegate(document.body, 'submit', PROJECT_LIFECYCLE_ACTIONS.relinkGitSource.selector, (event, target) => {
      event.preventDefault();
      void relinkProjectGitSource(target as HTMLFormElement);
    }),
  );
  // HS2-8QJ6W3: the prefix saves on Enter (submit) or when the field commits on blur (change);
  // typing alone never writes.
  lifetime.add(
    delegate(document.body, 'submit', PROJECT_LIFECYCLE_ACTIONS.setGitTicketPrefix.selector, (event, target) => {
      event.preventDefault();
      void setProjectGitTicketPrefix(target as HTMLFormElement);
    }),
  );
  lifetime.add(
    delegate(document.body, 'change', PROJECT_LIFECYCLE_ACTIONS.setGitTicketPrefix.selector, (_event, target) => {
      void setProjectGitTicketPrefix(target as HTMLFormElement);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.submitTicketStoreRemote.selector, () =>
      document.querySelector<HTMLFormElement>('#ticket-source-remote-form')?.requestSubmit(),
    ),
  );
  lifetime.add(
    delegate(document.body, 'submit', PROJECT_LIFECYCLE_ACTIONS.connectTicketStoreRemote.selector, (event, target) => {
      event.preventDefault();
      void connectCreatedGitRemote(target as HTMLFormElement);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.backTicketStoreRemote.selector, () => {
      ticketSourceSetupNavigation.value = 'pop';
      createdGitTicketStore.value = '';
      ticketSourceRemoteError.value = '';
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.createProjectGitSource.selector, () => {
      void createProjectGitSource();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.createProjectGitSourceCustom.selector, () => {
      void createProjectGitSource('custom');
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.linkExistingProjectGitSource.selector, () => {
      void createProjectGitSource('existing');
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.browseProjectPath.selector, (_event, target) => {
      void chooseProjectPath(target);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.recoverUnhealthyServer.selector, () => {
      void recoverUnhealthyProjectServer();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.reloadClient.selector, () => {
      window.location.reload();
    }),
  );
  lifetime.add(
    // One dismissal hides the newer-client notice for this loaded/served pair everywhere (HS2-KPJWBK).
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.dismissClientUpdateNotice.selector, () => {
      dismissClientUpdateNotice();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', PROJECT_LIFECYCLE_ACTIONS.reloadForClientUpdate.selector, () => {
      void reloadForClientUpdate();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
