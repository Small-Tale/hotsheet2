import { type Signal, signal } from 'kerfjs';

import {
  Api,
  type Capabilities,
  type Checkout,
  type CustomView,
  type ProviderAccount,
  type ProviderConnection,
  type ProviderDescriptor,
} from '../api';
import { REMEMBERED_OPEN_PROJECTS_KEY } from '../browser-storage';
import { opensProjectsRemotely } from '../client-origin';
import { copyWhenReady } from '../clipboard-when-ready';
import { resolveTicketSourceColor } from '../components/customization-palette';
import { type ProjectRestoreFailure, rememberedProjectName } from '../components/project-restore-error';
import { type ExternalProviderKind, type GithubAuthState, providerName } from '../components/provider-setup-form';
import type { Confirm } from '../confirmation';
import { githubAccountEndpoint } from '../github-account-endpoint';
import { githubAttachmentSettings } from '../github-attachment-settings';
import { githubSignInOrigin } from '../github-sign-in-origin';
import { assertHostAction } from '../host-only-actions';
import { type Control, type Project, type UnhealthyServerRecovery } from '../interactions/types';
import { localBridge, REMOTE_MIGRATION_JOBS_PATH } from '../local-bridge-client';
import { type MigrationJobClient, MigrationJobClient as MigrationJobs } from '../migration-job-client';
import { type MigrationJob } from '../migration-progress';
import { type ProjectTicketSources, projectTicketSources } from '../new-ticket-source';
import { openExternal } from '../open-external';
import type { PermissionAutomation } from '../permission-notifications';
import { openedProjectYieldsToSelection } from '../project-activation';
import { openProjectFetch, type ProjectOpenResult } from '../project-startup';
import {
  desktopRemoteBeginPair,
  type DesktopRemoteBundle,
  desktopRemoteChooseBundle,
  desktopRemoteDiscover,
  type DesktopRemoteDiscovery,
  desktopRemoteFinishPair,
  type DesktopRemoteFormDraft,
  desktopRemoteOpen,
  type DesktopRemotePairing,
  desktopRemoteRegisterBundle,
  desktopRemoteRemove,
  type DesktopRemoteServer,
  desktopRemoteServers as listDesktopRemoteServers,
} from '../remote-projects/client';
import { parseRemoteProjectId } from '../remote-projects/identity';
import { insertTabByRank, replaceTabInPlace } from '../tab-order';
import { normalizeTicketPrefix, ticketPrefixSavedMessage } from '../ticket-prefix';
import { customTicketViewKey, type TicketView } from '../ticket-views';
import { dismissHs1CleanupPrompt, hs1MigrationPromptDismissed, saveActiveProjectRoot } from '../workspace-session';

type DefaultProvider = ProjectTicketSources;

interface ProjectActivation {
  project: Project;
}

export interface ProjectLifecycleDependencies {
  projects: Signal<Project[]>;
  selectedProjectId: Signal<string>;
  selectedView: Signal<TicketView>;
  loading: Signal<boolean>;
  error: Signal<string>;
  hideVerifiedByProject: Signal<Record<string, boolean>>;
  providerCapabilities: Signal<Record<string, Capabilities>>;
  defaultProviders: Signal<Record<string, DefaultProvider | undefined>>;
  terminalDrawerSelected: Signal<string>;
  terminalDrawerVisible: Signal<boolean>;
  project: () => Project | undefined;
  rememberedProjectRoots: () => string[];
  activateOpenProject: (projectId: string) => ProjectActivation | undefined;
  /**
   * HS2-SYAXYQ: record the composer state for an activation of the already-selected project, as a
   * switching activation does, so a delayed session restore cannot reopen a composer the user
   * opened and cancelled during the refresh.
   */
  captureComposerRestoreIntent?: (projectId: string) => void;
  /** Bumped on every explicit project-tab selection, so an in-flight open can yield to it (HS2-YVBGW3). */
  projectSelectionGeneration?: () => number;
  loadPermissionAutomation: (project: Project) => Promise<PermissionAutomation>;
  setPermissionAutomation: (projectId: string, automation: PermissionAutomation) => void;
  startPermissionUpdates: () => void;
  syncProjectChangeStreams: () => void;
  refreshProject: (options?: { refreshRepository?: boolean; onAvailable?: () => void }) => Promise<unknown>;
  refreshCommands: (project: Project) => Promise<unknown>;
  refreshCustomViews: (project: Project) => Promise<unknown>;
  refreshDriveConnections: (project: Project, restoreDrawerTabs: boolean) => Promise<unknown>;
  refreshTerminalDashboard: () => Promise<unknown>;
  restoreProjectSession: (project: Project) => Promise<unknown>;
  projectSessionInteractionVersion: () => number;
  customViewFor: (view: TicketView, projectId: string) => CustomView | undefined;
  restoreCustomView: (view: CustomView) => void;
  observeTerminalDrawer: () => void;
  requestProjectRefresh: (project: Project) => Promise<unknown>;
  showToast: (message: string) => void;
  /** The shared in-app confirmation (HS2-6S1346). */
  confirm: Confirm;
}

/** Own project opening, restoration, migration, and ticket-provider setup state and actions. */
export function createProjectLifecycleController(dependencies: ProjectLifecycleDependencies) {
  const {
    projects,
    selectedProjectId,
    selectedView,
    loading,
    error,
    hideVerifiedByProject,
    providerCapabilities,
    defaultProviders,
    terminalDrawerSelected,
    terminalDrawerVisible,
  } = dependencies;
  const projectDialogOpen = signal(false),
    projectDialogError = signal(''),
    remoteProjectDialogOpen = signal(false),
    remoteProjectCheckouts = signal<Checkout[]>([]),
    remoteProjectLoading = signal(false),
    remoteProjectError = signal(''),
    projectSourceChoiceOpen = signal(false),
    desktopRemoteDialogOpen = signal(false),
    desktopRemoteFormOpen = signal(false),
    desktopRemoteServers = signal<DesktopRemoteServer[]>([]),
    desktopRemoteEditing = signal<DesktopRemoteServer | undefined>(undefined),
    desktopRemoteDiscovery = signal<DesktopRemoteDiscovery | undefined>(undefined),
    desktopRemotePairing = signal<DesktopRemotePairing | undefined>(undefined),
    desktopRemoteBundle = signal<DesktopRemoteBundle | undefined>(undefined),
    desktopRemoteFormDraft = signal<DesktopRemoteFormDraft>({ address: '', label: '' }),
    desktopRemoteBusy = signal(false),
    desktopRemoteError = signal(''),
    unhealthyServerRecovery = signal<UnhealthyServerRecovery | undefined>(undefined),
    unhealthyServerRecoveryBusy = signal(false),
    hs1MigrationProject = signal<Project | undefined>(undefined),
    hs1MigrationBusy = signal(false),
    hs1MigrationError = signal(''),
    migrationJobsByRoot = signal<Partial<Record<string, MigrationJob>>>({}),
    migrationConnectionErrors = signal<Record<string, string>>({}),
    migrationJobDetails = signal<Record<string, boolean>>({}),
    ticketSourceSetupProject = signal<Project | undefined>(undefined),
    ticketSourceSetupError = signal(''),
    providerConnections = signal<ProviderConnection[]>([]),
    providerSetupKind = signal<ExternalProviderKind | undefined>(undefined),
    providerEditingId = signal<string | undefined>(undefined),
    /** Machine-wide provider sign-ins and the projects using each (HS2-SM9PM8). */
    providerAccounts = signal<ProviderAccount[]>([]),
    providerAccountsError = signal(''),
    /** The account whose sign-out is in flight. */
    signingOutAccount = signal<string | undefined>(undefined),
    /** An unlinked source selected for removal from App Settings → Accounts. */
    unusedAccountSourceChoice = signal<string | undefined>(undefined),
    removingUnusedAccountSource = signal<string | undefined>(undefined),
    /** The GitLab or Jira account whose details prefill a new source's form (HS2-F5HNJN). */
    providerAccountChoice = signal<string | undefined>(undefined),
    providerSettingsBusy = signal(false),
    providerSettingsError = signal(''),
    providerRemovingId = signal<string | undefined>(undefined),
    githubAuth = signal<GithubAuthState | undefined>(undefined),
    ticketSourceSetupNavigation = signal<'none' | 'push' | 'pop'>('none'),
    createdGitTicketStore = signal(''),
    ticketSourceRemoteBusy = signal(false),
    ticketSourceRemoteError = signal(''),
    projectRestoreFailures = signal<ProjectRestoreFailure[]>([]),
    selectedProjectRestoreRoot = signal('');
  const projectsPendingActivation = new Set<string>();
  /** HS2-A3J61P: projects whose `openProject` is still in flight; that open activates them. */
  const projectsOpening = new Set<string>();
  /** Remembered startup position of each restored project, for out-of-order registration. */
  const restoreRanks = new Map<string, number>();

  const migrationJobs: MigrationJobClient = new MigrationJobs(
    (job) => {
      migrationJobsByRoot.value = { ...migrationJobsByRoot.value, [job.root]: job };
      migrationConnectionErrors.value = { ...migrationConnectionErrors.value, [job.root]: '' };
      if (job.status === 'running')
        projects.value = projects.value.map((item) =>
          item.root === job.root ? { ...item, hs1CleanupEligible: false } : item,
        );
    },
    async (job) => {
      const target = projects.value.find((item) => item.root === job.root);
      if (!target) return;
      const current = await localBridge.openProject(target.root, 'Could not refresh the completed migration.');
      if (migrationJobsByRoot.value[job.root]?.attempt !== job.attempt) return;
      migrationConnectionErrors.value = { ...migrationConnectionErrors.value, [job.root]: '' };
      projects.value = projects.value.map((item) => (item.root === target.root ? { ...item, ...current } : item));
      if (job.kind === 'import') {
        const descriptors = await new Api(target.apiPath).providers();
        if (migrationJobsByRoot.value[job.root]?.attempt !== job.attempt) return;
        defaultProviders.value = {
          ...defaultProviders.value,
          [target.id]: projectTicketSources(descriptors),
        };
        providerCapabilities.value = {
          ...providerCapabilities.value,
          ...Object.fromEntries(descriptors.map((item) => [item.connection_id, item.capabilities])),
        };
        await dependencies.requestProjectRefresh(target);
      }
    },
    (root, message) => {
      migrationConnectionErrors.value = { ...migrationConnectionErrors.value, [root]: message };
    },
    undefined,
    opensProjectsRemotely() ? REMOTE_MIGRATION_JOBS_PATH : undefined,
  );

  function hs1SourceIdentity(value: Project) {
    return [value.hs1DatabasePath, value.hs1PostgresVersion].filter(Boolean).join('\u0000');
  }

  function retainProjectRestoreFailure(root: string, message: string, recoveryPid?: number, busy = false) {
    const failure: ProjectRestoreFailure = {
      root,
      name: rememberedProjectName(root),
      error: message,
      recoveryPid,
      busy,
    };
    projectRestoreFailures.value = [...projectRestoreFailures.value.filter((item) => item.root !== root), failure];
  }

  async function wireOpenedProject(
    root: string,
    opened: Extract<ProjectOpenResult, { ok: true }>,
    restoreIndex?: number,
  ) {
    const { project: value, providers: descriptors } = opened;
    const recoveredFailure = projectRestoreFailures.value.some((item) => item.root === root);
    projectRestoreFailures.value = projectRestoreFailures.value.filter((item) => item.root !== root);
    // A selected still-opening tab keeps its selection so startup can reveal it once settled (HS2-XGSSK1).
    if (recoveredFailure && selectedProjectRestoreRoot.value === root) selectedProjectRestoreRoot.value = '';
    if (restoreIndex === undefined) projects.value = replaceTabInPlace(projects.value, (item) => item.id, value);
    else {
      // Startup registers the active project first; keep every tab in its remembered position.
      if (!restoreRanks.has(value.id)) restoreRanks.set(value.id, restoreIndex);
      projects.value = insertTabByRank(
        projects.value,
        (item) => item.id,
        value,
        restoreRanks.get(value.id)!,
        (item) => restoreRanks.get(item.id),
      );
    }
    hideVerifiedByProject.value = {
      ...hideVerifiedByProject.value,
      [value.id]: localStorage.getItem(`hotsheet.project.${value.id}.hide-verified-column`) === 'true',
    };
    dependencies.setPermissionAutomation(value.id, await dependencies.loadPermissionAutomation(value));
    defaultProviders.value = {
      ...defaultProviders.value,
      [value.id]: projectTicketSources(descriptors),
    };
    providerCapabilities.value = {
      ...providerCapabilities.value,
      ...Object.fromEntries(descriptors.map((item) => [item.connection_id, item.capabilities])),
    };
    projectsPendingActivation.add(value.id);
    await migrationJobs
      .join(value.root)
      .then((job) => {
        if (!job)
          migrationJobsByRoot.value = Object.fromEntries(
            Object.entries(migrationJobsByRoot.value).filter(([candidate]) => candidate !== value.root),
          );
      })
      .catch(() => undefined);
  }

  function presentOpenedProjectSetup(value: Project) {
    projectsPendingActivation.delete(value.id);
    const migrationTarget =
        value.needsHs1Migration &&
        !migrationJobsByRoot.value[value.root] &&
        !hs1MigrationPromptDismissed(localStorage, value.id, hs1SourceIdentity(value))
          ? value
          : undefined,
      setupTarget = value.needsTicketSetup && !value.needsHs1Migration ? value : undefined,
      openingDialog = document.querySelector<Control>('[data-project-dialog]'),
      waitForProjectDialog = Boolean((migrationTarget || setupTarget) && openingDialog?.open);
    ticketSourceSetupNavigation.value = 'none';
    createdGitTicketStore.value = '';
    ticketSourceRemoteError.value = '';
    hs1MigrationError.value = '';
    const presentSetup = () => {
      if (dependencies.project()?.id !== value.id) return;
      hs1MigrationProject.value = migrationTarget;
      ticketSourceSetupProject.value = setupTarget;
    };
    if (waitForProjectDialog) openingDialog!.addEventListener('close', presentSetup, { once: true });
    projectDialogOpen.value = false;
    if (!waitForProjectDialog) presentSetup();
    else {
      hs1MigrationProject.value = undefined;
      ticketSourceSetupProject.value = undefined;
    }
    ticketSourceSetupError.value = '';
  }

  async function activateOpenedProject(value: Project) {
    if (selectedProjectId.value !== value.id) {
      if (!dependencies.activateOpenProject(value.id)) throw new Error('Could not activate the opened project.');
    } else {
      dependencies.captureComposerRestoreIntent?.(value.id);
      saveActiveProjectRoot(localStorage, value.root);
      terminalDrawerSelected.value =
        localStorage.getItem(`hotsheet.project.${value.id}.terminal-drawer-selection`) || 'grid';
    }
    presentOpenedProjectSetup(value);
    let available!: () => void;
    const firstTickets = new Promise<void>((resolve) => {
      available = resolve;
    });
    let earlyRestore: Promise<unknown> | undefined;
    let earlyInteractionVersion = 0;
    const finishing = Promise.all([
      dependencies.refreshProject({ refreshRepository: true, onAvailable: available }),
      dependencies.refreshCommands(value),
      dependencies.refreshCustomViews(value),
      dependencies.refreshDriveConnections(value, true),
      ...(terminalDrawerVisible.value ? [dependencies.refreshTerminalDashboard()] : []),
    ]).then(async () => {
      if (earlyRestore) await earlyRestore;
      if (selectedProjectId.value !== value.id) return;
      // A saved external selection can be restored once the full page arrives.
      // Do not replay the saved session over anything the user changed meanwhile.
      if (!earlyRestore || dependencies.projectSessionInteractionVersion() === earlyInteractionVersion)
        await dependencies.restoreProjectSession(value);
      if (selectedProjectId.value !== value.id) return;
      const restored = dependencies.customViewFor(selectedView.value, value.id);
      if (restored) dependencies.restoreCustomView(restored);
      else if (customTicketViewKey(selectedView.value)) selectedView.value = 'all';
      if (terminalDrawerVisible.value) dependencies.observeTerminalDrawer();
    });
    // Startup can reveal local tickets before an external credential prompt resolves.
    // Keep the full refresh and session reconciliation running after that first paint.
    const first = await Promise.race([
      firstTickets.then(() => 'available' as const),
      finishing.then(() => 'complete' as const),
    ]);
    if (first === 'available' && selectedProjectId.value === value.id) {
      earlyRestore = dependencies.restoreProjectSession(value);
      await earlyRestore;
      earlyInteractionVersion = dependencies.projectSessionInteractionVersion();
    }
    void finishing.catch(() => undefined);
  }

  async function openProject(
    root: string,
    ticketStore?: string,
    remember = true,
    reportError = true,
    retainFailure = false,
  ) {
    loading.value = true;
    unhealthyServerRecovery.value = undefined;
    if (reportError) error.value = '';
    const selectionAtStart = dependencies.projectSelectionGeneration?.();
    let openingId: string | undefined;
    try {
      const opened = await openProjectFetch(root, ticketStore);
      if (!opened.ok) {
        unhealthyServerRecovery.value = opened.recovery;
        throw new Error(opened.error);
      }
      openingId = opened.project.id;
      projectsOpening.add(openingId);
      await wireOpenedProject(root, opened);
      // A retried tab that followed a relocated checkout forgets its old root (HS2-86ES0B).
      if (remember || opened.project.root !== root)
        localStorage.setItem(REMEMBERED_OPEN_PROJECTS_KEY, JSON.stringify(dependencies.rememberedProjectRoots()));
      dependencies.startPermissionUpdates();
      dependencies.syncProjectChangeStreams();
      // The opened tab is visible while the open finishes; if the user picked a tab meanwhile, that
      // explicit choice wins instead of being overridden when the open completes (HS2-YVBGW3).
      if (
        openedProjectYieldsToSelection(
          selectionAtStart,
          dependencies.projectSelectionGeneration?.(),
          dependencies.project()?.id,
          opened.project.id,
        )
      )
        presentOpenedProjectSetup(opened.project);
      else await activateOpenedProject(opened.project);
      return opened.project;
    } catch (reason) {
      const message = reason instanceof Error ? reason.message : String(reason);
      if (retainFailure) retainProjectRestoreFailure(root, message, unhealthyServerRecovery.value?.expected.pid);
      if (reportError) error.value = message;
      return false;
    } finally {
      if (openingId) projectsOpening.delete(openingId);
      loading.value = false;
    }
  }

  async function retryProjectRestore(root: string) {
    const failure = projectRestoreFailures.value.find((item) => item.root === root);
    if (!failure || failure.busy) return;
    retainProjectRestoreFailure(root, failure.error, failure.recoveryPid, true);
    await openProject(root, undefined, false, false, true);
  }

  async function recoverUnhealthyProjectServer() {
    const recovery = unhealthyServerRecovery.value,
      form = document.querySelector<HTMLFormElement>('[data-action="open-project-form"]');
    if (!recovery || !form || unhealthyServerRecoveryBusy.value) return;
    unhealthyServerRecoveryBusy.value = true;
    projectDialogError.value = '';
    try {
      const result = await localBridge.recoverUnhealthyServer(recovery);
      if (!result.recovered) throw new Error(result.error ?? 'Could not recover the unresponsive server.');
      const root = (form.querySelector('[name="project-root"]') as Control).value;
      await openProject(root);
    } catch (reason) {
      projectDialogError.value = reason instanceof Error ? reason.message : String(reason);
    } finally {
      unhealthyServerRecoveryBusy.value = false;
    }
  }

  async function chooseHs1TicketStore() {
    let chosen: { path?: string };
    try {
      chosen = await localBridge.chooseFolder('Could not choose a ticket repository folder.');
    } catch (reason) {
      hs1MigrationError.value = reason instanceof Error ? reason.message : String(reason);
      return;
    }
    const input = document.querySelector<Control>('[name="hs1-ticket-store"]');
    if (input && chosen.path) input.value = chosen.path;
  }

  async function importHs1Project(form: HTMLFormElement) {
    const target = hs1MigrationProject.value,
      location = form.querySelector<Control>('[name="hs1-ticket-store"]')?.value.trim();
    if (!target || !location || hs1MigrationBusy.value) return;
    hs1MigrationBusy.value = true;
    hs1MigrationError.value = '';
    try {
      await migrationJobs.start({ projectId: target.id, root: target.root, location, kind: 'import' });
      if (hs1MigrationProject.value?.id === target.id) hs1MigrationProject.value = undefined;
    } catch (reason) {
      hs1MigrationError.value = reason instanceof Error ? reason.message : String(reason);
    } finally {
      hs1MigrationBusy.value = false;
    }
  }

  async function removeOldHs1Data() {
    const current = dependencies.project();
    const repair = Boolean(current?.hs1RegistrationRepairAvailable && !current.hs1CleanupEligible);
    if (!current || (!current.hs1CleanupEligible && !repair)) return;
    // Both change files outside the app's undo, so they are confirmed in app (HS2-6S1346).
    const proceed = await dependencies.confirm(
      repair
        ? {
            title: 'Repair the old Hot Sheet 1 registration?',
            message:
              'This repairs the project’s old Hot Sheet 1 saved-project and channel registrations. The verified backup and project files are kept.',
            confirmLabel: 'Repair Registration',
          }
        : {
            title: 'Delete the old Hot Sheet 1 files?',
            message: 'This deletes the old Hot Sheet 1 files from this project. Backups are kept.',
            confirmLabel: 'Delete Old Files',
            tone: 'danger',
          },
    );
    if (!proceed) return;
    try {
      const result = await localBridge.removeHs1Data(current.id);
      dismissHs1CleanupPrompt(localStorage, current.id, hs1SourceIdentity(current));
      projects.value = projects.value.map((item) =>
        item.id === current.id
          ? {
              ...item,
              hs1CleanupEligible: false,
              hs1RegistrationRepairAvailable: false,
              needsHs1Migration: false,
              hs1DatabasePath: undefined,
              hs1SourcePath: undefined,
              hs1PostgresVersion: undefined,
            }
          : item,
      );
      dependencies.showToast(
        repair
          ? 'Repaired the old Hot Sheet 1 project registration; the verified backup was kept.'
          : `Removed ${result.removed.length} old Hot Sheet 1 item${result.removed.length === 1 ? '' : 's'}; backups were kept.`,
      );
    } catch (reason) {
      error.value = reason instanceof Error ? reason.message : String(reason);
    }
  }

  async function createProjectGitSource(mode: 'default' | 'custom' | 'existing' = 'default') {
    const target = ticketSourceSetupProject.value;
    if (!target || providerSettingsBusy.peek()) return;
    ticketSourceSetupError.value = '';
    providerSettingsBusy.value = true;
    loading.value = true;
    try {
      // Linking the new store names a host path, which needs host access (HS2-CGXGWY).
      assertHostAction('git-source-link');
      let location: string | undefined;
      if (mode !== 'default') {
        const chosen = await localBridge.chooseFolder('Could not choose a ticket repository folder.');
        if (!chosen.path) return;
        location = chosen.path;
      }
      const result = await localBridge.setupGit(target.root, location, mode === 'existing');
      if (!result.ticketStore || !result.connectionId)
        throw new Error(result.error ?? 'Could not prepare the git ticket repository.');
      if (mode === 'existing' && !result.existing)
        throw new Error(
          'The local bridge did not confirm an existing ticket repository. Reopen the project and try again.',
        );
      if (ticketSourceSetupProject.peek() !== target) return;
      if (result.existing && mode !== 'existing') {
        const useExisting = await dependencies.confirm({
          title: 'Use this existing ticket repository?',
          message: `A Hot Sheet 2 ticket repository already exists at ${result.ticketStore}.`,
          confirmLabel: 'Link Repository',
        });
        if (!useExisting || ticketSourceSetupProject.peek() !== target) return;
      }
      const client = new Api(target.apiPath),
        checkout = await client.addCheckoutSource(
          target.id,
          {
            id: result.connectionId,
            provider: 'git',
            locator: result.ticketStore,
            name: 'Hot Sheet Git',
            default: Boolean(target.needsTicketSetup),
            settings: {},
          },
          Boolean(target.needsTicketSetup),
        ),
        updated = { ...target, stores: checkout.stores, needsTicketSetup: false };
      projects.value = projects.value.map((item) =>
        item.id === target.id ? { ...item, stores: checkout.stores, needsTicketSetup: false } : item,
      );
      if (ticketSourceSetupProject.peek() === target) {
        if (result.existing) {
          ticketSourceSetupProject.value = undefined;
        } else {
          ticketSourceSetupProject.value = updated;
          createdGitTicketStore.value = result.ticketStore;
          ticketSourceSetupNavigation.value = 'push';
          requestAnimationFrame(() => document.querySelector<HTMLElement>('[name="ticket-store-remote"]')?.focus());
        }
      }
      if (result.existing) dependencies.showToast('Ticket repository linked.');
      const descriptors = await client.providers();
      defaultProviders.value = {
        ...defaultProviders.value,
        [target.id]: projectTicketSources(descriptors),
      };
      providerCapabilities.value = {
        ...providerCapabilities.value,
        ...Object.fromEntries(descriptors.map((item) => [item.connection_id, item.capabilities])),
      };
      await dependencies.refreshProject();
    } catch (reason) {
      ticketSourceSetupError.value = reason instanceof Error ? reason.message : String(reason);
    } finally {
      providerSettingsBusy.value = false;
      loading.value = false;
    }
  }

  async function connectCreatedGitRemote(form: HTMLFormElement) {
    const target = ticketSourceSetupProject.value,
      store = createdGitTicketStore.value,
      remote = form.querySelector<Control>('[name="ticket-store-remote"]')?.value.trim();
    if (!target || !store || !remote || ticketSourceRemoteBusy.value) return;
    ticketSourceRemoteBusy.value = true;
    ticketSourceRemoteError.value = '';
    try {
      if (target.hs1ImportCompleted) {
        await migrationJobs.start({ projectId: target.id, root: target.root, location: store, kind: 'backup', remote });
        if (ticketSourceSetupProject.value?.id === target.id) {
          ticketSourceSetupProject.value = undefined;
          createdGitTicketStore.value = '';
        }
        return;
      }
      const result = await localBridge.setupGitRemote(store, remote);
      if (!result.connected) throw new Error(result.error ?? 'Could not connect the Git remote.');
      dependencies.showToast('Ticket repository connected and backed up.');
      ticketSourceSetupProject.value = undefined;
      createdGitTicketStore.value = '';
    } catch (reason) {
      ticketSourceRemoteError.value = reason instanceof Error ? reason.message : String(reason);
    } finally {
      ticketSourceRemoteBusy.value = false;
    }
  }

  /**
   * A refused ticket source or account action (HS2-M4P3QM): the panel keeps the reason inline and the
   * app toast announces it. Validation and read failures stay inline only.
   */
  function sourceActionFailed(summary: string, reason: unknown) {
    const message = reason instanceof Error ? reason.message : String(reason);
    providerSettingsError.value = message;
    dependencies.showToast(`${summary} ${message}`);
  }
  function accountActionFailed(summary: string, reason: unknown) {
    const message = reason instanceof Error ? reason.message : String(reason);
    providerAccountsError.value = message;
    dependencies.showToast(`${summary} ${message}`);
  }

  async function refreshProviderConnections(current = dependencies.project(), quiet = false) {
    if (!current) return;
    try {
      const client = new Api(current.apiPath, '', { trackBusy: !quiet }),
        [connections, descriptors] = await Promise.all([client.connections(), client.providers()]);
      if (dependencies.project()?.id !== current.id) return;
      providerConnections.value = connections;
      applyProviderDescriptors(current, descriptors);
      providerSettingsError.value = '';
    } catch (reason) {
      if (dependencies.project()?.id === current.id)
        providerSettingsError.value = reason instanceof Error ? reason.message : String(reason);
    }
  }

  async function saveExternalProvider(form: HTMLFormElement) {
    const current = ticketSourceSetupProject.value ?? dependencies.project(),
      kind = providerSetupKind.value,
      editingId = providerEditingId.value;
    if (!current || !kind || providerSettingsBusy.value) return;
    const values = new FormData(form),
      read = (field: string) => {
        const value = values.get(field);
        return typeof value === 'string' ? value.trim() : '';
      },
      existing = editingId ? providerConnections.value.find((item) => item.id === editingId) : undefined,
      // New connections get a server-generated id; an empty display name uses the provider's name (HS2-48GA17).
      id = editingId ?? '',
      name = read('connection-name') || providerName(kind),
      locator = read('connection-locator'),
      existingCredential = (existing?.settings.credential as { secret?: unknown } | undefined)?.secret,
      credential =
        kind === 'github'
          ? (githubAuth.value?.credential ?? (typeof existingCredential === 'string' ? existingCredential : ''))
          : read('credential-reference'),
      makeDefault = values.get('make-default') === 'on',
      sourceColor = read('project-source-color'),
      previousColor = defaultProviders.value[current.id]?.sources.find(
        (item) => item.connectionId === editingId,
      )?.color;
    if (!locator || (kind !== 'jira' && !locator.includes('/'))) {
      providerSettingsError.value =
        kind === 'jira' ? 'Enter the Jira project key.' : 'Enter a namespace/repository path.';
      return;
    }
    if (!credential) {
      providerSettingsError.value =
        kind === 'github' ? 'Sign in with GitHub first.' : 'Enter an existing OS-keychain credential reference.';
      return;
    }
    const existingApiBase = existing?.settings.api_base,
      settings: Record<string, unknown> = { credential: { secret: credential } },
      // GitHub has no API-base field: keep an edit's endpoint, transport a reused account's
      // full endpoint, or derive it only for a fresh sign-in (HS2-1JT25R, HS2-WV6QCR).
      apiBase =
        kind === 'github'
          ? editingId
            ? typeof existingApiBase === 'string'
              ? existingApiBase
              : ''
            : githubAuth.value?.account
              ? (githubAuth.value.reusedApiBase ?? '')
              : githubAuth.value?.enterpriseUrl
                ? `${githubAuth.value.enterpriseUrl}/api/v3`
                : ''
          : read('api-base'),
      email = read('jira-email');
    if (apiBase) settings[kind === 'jira' ? 'base_url' : 'api_base'] = apiBase;
    if (kind === 'github') {
      const attachments = githubAttachmentSettings(
        read('attachment-repo'),
        read('attachment-folder'),
        read('attachment-branch'),
      );
      if (attachments.error) {
        providerSettingsError.value = attachments.error;
        return;
      }
      Object.assign(settings, attachments.settings);
    }
    if (kind === 'jira') {
      if (!email || !apiBase) {
        providerSettingsError.value = 'Jira requires the account email and site URL.';
        return;
      }
      settings.email = email;
    }
    const wasProjectDefault = Boolean(
        editingId &&
        defaultProviders.value[current.id]?.sources.some((item) => item.connectionId === editingId && item.default),
      ),
      connection: ProviderConnection = {
        id,
        provider: kind,
        locator,
        name,
        // A project's default is its checkout's, never a flag on the record (HS2-3SCH1K).
        default: existing?.default ?? false,
        settings,
      };
    providerSettingsBusy.value = true;
    providerSettingsError.value = '';
    try {
      const client = new Api(current.apiPath),
        // A new source is created owned by this project: record and link in one request (HS2-SM9PM8).
        saved = editingId
          ? await client.updateConnection(editingId, connection)
          : await client.createConnection(connection, makeDefault, kind === 'github' && !githubAuth.value?.account);
      if (editingId && makeDefault !== wasProjectDefault)
        await client.setCheckoutDefaultSource(current.id, makeDefault ? editingId : null);
      if (editingId && sourceColor && resolveTicketSourceColor(sourceColor) !== resolveTicketSourceColor(previousColor))
        await client.setCheckoutSourceColor(current.id, editingId, sourceColor);
      await reloadProviderDescriptors(client, current);
      projects.value = projects.value.map((item) =>
        item.id === current.id ? { ...item, needsTicketSetup: false } : item,
      );
      ticketSourceSetupProject.value = undefined;
      providerSetupKind.value = undefined;
      providerEditingId.value = undefined;
      await dependencies.refreshProject();
      dependencies.showToast(editingId ? `${saved.name ?? saved.id} updated.` : `${saved.name ?? saved.id} connected.`);
    } catch (reason) {
      sourceActionFailed(editingId ? `Could not update ${name}.` : `Could not connect ${name}.`, reason);
    } finally {
      providerSettingsBusy.value = false;
    }
  }

  async function reloadProviderDescriptors(client: Api, current: Project) {
    providerConnections.value = await client.connections();
    applyProviderDescriptors(current, await client.providers());
  }

  function applyProviderDescriptors(current: Project, descriptors: ProviderDescriptor[]) {
    defaultProviders.value = {
      ...defaultProviders.value,
      [current.id]: projectTicketSources(descriptors),
    };
    providerCapabilities.value = {
      ...providerCapabilities.value,
      ...Object.fromEntries(descriptors.map((item) => [item.connection_id, item.capabilities])),
    };
  }

  /** Run one change to this project's checkout sources, then refresh what depends on them (HS2-3SCH1K). */
  async function changeProjectSources(change: (client: Api, current: Project) => Promise<unknown>, done: string) {
    const current = dependencies.project();
    if (!current || providerSettingsBusy.value) return;
    providerSettingsBusy.value = true;
    providerSettingsError.value = '';
    try {
      const client = new Api(current.apiPath);
      await change(client, current);
      await reloadProviderDescriptors(client, current);
      await dependencies.refreshProject();
      dependencies.showToast(done);
    } catch (reason) {
      sourceActionFailed('Could not change the ticket source.', reason);
    } finally {
      providerSettingsBusy.value = false;
    }
  }

  /**
   * Open the source's editor straight at its inline removal confirmation (HS2-SM9PM8): removing a source
   * deletes its connection when no other project uses it, so it is never a one-click row action.
   */
  function requestProjectSourceRemoval(id: string) {
    const current = dependencies.project(),
      connection = providerConnections.value.find((item) => item.id === id);
    if (!current || !connection) return;
    ticketSourceSetupNavigation.value = 'none';
    ticketSourceSetupProject.value = current;
    providerSetupKind.value = connection.provider as ExternalProviderKind;
    providerEditingId.value = id;
    providerRemovingId.value = id;
    providerSettingsError.value = '';
    void loadEditingGitHubRepositories(connection, current);
  }

  /** Make one of this project's sources the default for new tickets. */
  function setProjectDefaultSource(id: string) {
    const name = defaultProviders.value[dependencies.project()?.id ?? '']?.sources.find(
      (item) => item.connectionId === id,
    )?.name;
    return changeProjectSources(
      (client, current) => client.setCheckoutDefaultSource(current.id, id),
      `${name ?? id} is now this project's default source.`,
    );
  }

  function setProjectSourceColor(id: string, color: string) {
    return changeProjectSources(
      (client, current) => client.setCheckoutSourceColor(current.id, id, color),
      'Ticket source color updated.',
    );
  }

  /**
   * Save the edited Git source's ticket prefix from its form (HS2-8QJ6W3), on Enter or when the
   * field loses focus. An unchanged or invalid value never reaches the server.
   */
  async function setProjectGitTicketPrefix(form: HTMLFormElement) {
    const id = providerEditingId.value,
      raw = new FormData(form).get('git-ticket-prefix'),
      current = defaultProviders.value[dependencies.project()?.id ?? '']?.sources.find(
        (item) => item.connectionId === id,
      )?.ticketPrefix;
    if (!id || typeof raw !== 'string') return;
    const result = normalizeTicketPrefix(raw);
    if ('error' in result) {
      providerSettingsError.value = result.error;
      return;
    }
    if (result.prefix === current) {
      providerSettingsError.value = '';
      return;
    }
    await changeProjectSources(
      (client, project) => client.setCheckoutSourceTicketPrefix(project.id, id, result.prefix),
      ticketPrefixSavedMessage(result.prefix),
    );
  }

  async function relinkProjectGitSource(form: HTMLFormElement) {
    const current = ticketSourceSetupProject.value ?? dependencies.project(),
      id = providerEditingId.value,
      rawPath = new FormData(form).get('git-store-path'),
      reviewUnverifiedRecovery = new FormData(form).get('review-unverified-recovery') === 'on',
      path = typeof rawPath === 'string' ? rawPath.trim() : '';
    if (!current || !id || providerSettingsBusy.value) return;
    if (!path) {
      providerSettingsError.value = 'Enter the new ticket repository folder path.';
      return;
    }
    providerSettingsBusy.value = true;
    providerSettingsError.value = '';
    try {
      const client = new Api(current.apiPath);
      const result = await client.relinkCheckoutGitSource(current.id, id, path, reviewUnverifiedRecovery);
      projects.value = projects.value.map((project) => {
        const checkout = result.checkouts.find((entry) => entry.id === project.id);
        return checkout ? { ...project, stores: checkout.stores } : project;
      });
      const updatedProviders = { ...defaultProviders.value };
      for (const checkout of result.checkouts) {
        const previous = updatedProviders[checkout.id];
        const source = checkout.sources?.find((entry) => entry.connection_id === result.connection_id);
        if (!previous || !source) continue;
        updatedProviders[checkout.id] = {
          ...previous,
          connectionId: previous.connectionId === id ? result.connection_id : previous.connectionId,
          sources: previous.sources.map((item) =>
            item.connectionId === id ? { ...item, connectionId: result.connection_id, locator: source.locator } : item,
          ),
        };
      }
      defaultProviders.value = updatedProviders;
      if (Object.hasOwn(providerCapabilities.value, id))
        providerCapabilities.value = {
          ...providerCapabilities.value,
          [result.connection_id]: providerCapabilities.value[id],
        };
      ticketSourceSetupProject.value = projects.value.find((project) => project.id === current.id) ?? current;
      providerEditingId.value = result.connection_id;
      let refreshFailed = false;
      for (const checkout of result.checkouts) {
        const project = projects.value.find((item) => item.id === checkout.id);
        if (!project) continue;
        try {
          const projectClient = new Api(project.apiPath);
          applyProviderDescriptors(project, await projectClient.providers());
          await dependencies.requestProjectRefresh(project);
        } catch {
          refreshFailed = true;
        }
      }
      dependencies.showToast(
        result.checkouts.length ? 'Ticket repository location updated.' : 'Location is unchanged.',
      );
      if (refreshFailed)
        providerSettingsError.value = 'Location saved, but tickets could not refresh. Reopen the project.';
    } catch (reason) {
      sourceActionFailed('Could not change the ticket repository location.', reason);
    } finally {
      providerSettingsBusy.value = false;
    }
  }

  /**
   * Switch the connection open for editing off or back on (HS2-SF6W34). While disabled the server
   * neither reads nor writes it, so its tickets drop out of the refreshed views.
   */
  async function toggleProviderDisabled() {
    const current = ticketSourceSetupProject.value ?? dependencies.project(),
      id = providerEditingId.value,
      connection = providerConnections.value.find((item) => item.id === id);
    if (!current || !id || !connection || providerSettingsBusy.value) return;
    const disabled = !connection.disabled;
    providerSettingsBusy.value = true;
    providerSettingsError.value = '';
    try {
      const client = new Api(current.apiPath);
      await client.setConnectionDisabled(id, disabled);
      await reloadProviderDescriptors(client, current);
      ticketSourceSetupProject.value = undefined;
      providerSetupKind.value = undefined;
      providerEditingId.value = undefined;
      providerRemovingId.value = undefined;
      await dependencies.refreshProject();
      dependencies.showToast(`${connection.name ?? id} ${disabled ? 'disabled' : 'enabled'}.`);
    } catch (reason) {
      sourceActionFailed(`Could not ${disabled ? 'disable' : 'enable'} ${connection.name ?? id}.`, reason);
    } finally {
      providerSettingsBusy.value = false;
    }
  }

  /** Ask to confirm permanently removing the connection open for editing (HS2-724S9N). */
  function requestProviderRemoval() {
    providerRemovingId.value = providerEditingId.value;
    providerSettingsError.value = '';
  }
  function cancelProviderRemoval() {
    providerRemovingId.value = undefined;
  }
  /** Remove the confirmed Git or external source from this project, then close the dialog. */
  async function removeExternalProvider() {
    const current = ticketSourceSetupProject.value ?? dependencies.project(),
      id = providerRemovingId.value;
    if (!current || !id || id !== providerEditingId.value || providerSettingsBusy.value) return;
    const connection = providerConnections.value.find((item) => item.id === id);
    const sourceName = defaultProviders.value[current.id]?.sources.find((source) => source.connectionId === id)?.name;
    providerSettingsBusy.value = true;
    providerSettingsError.value = '';
    try {
      const client = new Api(current.apiPath),
        // Removes it from this project only; the connection goes too once no project uses it (HS2-SM9PM8).
        result = await client.removeCheckoutSource(current.id, id),
        others = (connection?.projects ?? []).filter((project) => project.id !== current.id);
      await reloadProviderDescriptors(client, current);
      ticketSourceSetupProject.value = undefined;
      providerSetupKind.value = undefined;
      providerEditingId.value = undefined;
      providerRemovingId.value = undefined;
      await dependencies.refreshProject();
      dependencies.showToast(
        result.removed_connection || !others.length
          ? `${connection?.name ?? sourceName ?? id} removed from this project.`
          : `${connection?.name ?? sourceName ?? id} removed from this project; ${others.map((item) => item.alias).join(', ')} still use it.`,
      );
    } catch (reason) {
      sourceActionFailed(`Could not remove ${connection?.name ?? sourceName ?? id}.`, reason);
    } finally {
      providerSettingsBusy.value = false;
    }
  }

  /** The Enterprise web origin typed in the form: `https://host[:port]`, or an error message. */
  function enterpriseOrigin(form: HTMLFormElement): { origin: string } | { error: string } {
    const origin = githubSignInOrigin(form.querySelector<Control>('[name="github-enterprise-url"]')?.value ?? '');
    return origin
      ? { origin }
      : { error: 'Enter your GitHub Enterprise server address, such as https://github.example.com.' };
  }

  let githubPopup: Window | null = null;
  const GITHUB_POPUP = 'hotsheet-github-sign-in',
    GITHUB_POPUP_FEATURES = 'popup,width=560,height=760';

  /**
   * Sign in with GitHub's device flow (HS2-1JT25R). Called from the click itself: the sized popup and
   * the clipboard write both start before the first await, while the browser still treats them as
   * user-initiated. The popup is pointed at GitHub once the one-time code exists and is closed again
   * when GitHub authorizes Hot Sheet.
   */
  async function startGitHubSignIn(form: HTMLFormElement) {
    const target = ticketSourceSetupProject.value,
      current = githubAuth.value;
    if (!target || current?.state === 'waiting') return;
    providerSettingsError.value = '';
    const enterprise = current?.enterprise ? enterpriseOrigin(form) : undefined;
    if (enterprise && 'error' in enterprise) {
      githubAuth.value = { ...current!, state: 'idle', message: enterprise.error };
      return;
    }
    const webBase = enterprise?.origin ?? 'https://github.com',
      enterpriseUrl = webBase === 'https://github.com' ? undefined : webBase;
    let provideCode!: (code: string) => void, withholdCode!: (reason: unknown) => void;
    const code = new Promise<string>((resolve, reject) => {
      provideCode = resolve;
      withholdCode = reject;
    });
    // HS2-8ECJ8W: opening the popup consumes transient activation in WebKit.
    const copied = copyWhenReady(code);
    githubPopup = openExternal('', GITHUB_POPUP, GITHUB_POPUP_FEATURES);
    try {
      const client = new Api(target.apiPath),
        started = await client.startGitHubAuth(webBase);
      provideCode(started.user_code);
      if (githubPopup && !githubPopup.closed) githubPopup.location.href = started.verification_uri;
      // No sized popup (the desktop app, or a blocked popup): open GitHub directly now that the
      // code exists; the desktop shell sends it to the system browser (HS2-0A7FWS).
      else githubPopup = openExternal(started.verification_uri, GITHUB_POPUP, GITHUB_POPUP_FEATURES);
      githubAuth.value = {
        session: started.session_id,
        userCode: started.user_code,
        verificationUri: started.verification_uri,
        state: 'waiting',
        enterprise: current?.enterprise,
        enterpriseUrl,
      };
      void copied.then((ok) => {
        if (githubAuth.value?.session === started.session_id) githubAuth.value = { ...githubAuth.value, copied: ok };
      });
      const result = await client.waitGitHubAuth(started.session_id);
      // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Async cancellation may replace the live auth signal while this request is pending. (HS2-DHYGXJ)
      if (githubAuth.value?.session !== started.session_id || result.state === 'pending') return;
      if (result.state === 'authorized') {
        closeGitHubPopup();
        githubAuth.value = { ...githubAuth.value, state: 'authorized', credential: result.credential_reference };
        await loadGitHubRepositories(client, started.session_id);
      } else {
        githubAuth.value = {
          ...githubAuth.value,
          state: result.state,
          message: result.state === 'error' ? result.message : undefined,
        };
      }
    } catch (reason) {
      withholdCode(reason);
      closeGitHubPopup();
      sourceActionFailed('Could not start GitHub sign-in.', reason);
    }
  }

  function closeGitHubPopup() {
    if (githubPopup && !githubPopup.closed) githubPopup.close();
    githubPopup = null;
  }

  /** Switch the not-yet-started sign-in between GitHub.com and GitHub Enterprise. */
  function chooseGitHubEnterprise(enterprise: boolean) {
    const current = githubAuth.value;
    if (current?.state === 'waiting') return;
    githubAuth.value = {
      session: '',
      userCode: '',
      verificationUri: '',
      state: 'idle',
      enterprise,
      enterpriseUrl: current?.enterpriseUrl,
    };
  }

  /** Copy the waiting code again, for when the automatic copy was refused or overwritten. */
  async function copyGitHubCode() {
    const current = githubAuth.value;
    if (current?.state !== 'waiting') return;
    const ok = await copyWhenReady(Promise.resolve(current.userCode));
    if (githubAuth.value?.session === current.session) githubAuth.value = { ...githubAuth.value, copied: ok };
    dependencies.showToast(ok ? 'Code copied.' : 'Copy the code shown in the dialog.');
  }

  /** Bring the GitHub window back if the user closed it before approving. */
  function reopenGitHubSignIn() {
    const current = githubAuth.value;
    if (current?.state !== 'waiting') return;
    githubPopup = openExternal(current.verificationUri, GITHUB_POPUP, GITHUB_POPUP_FEATURES);
  }

  /**
   * List (or re-list) the repositories the signed-in session — or a reused account (HS2-SM9PM8) — can
   * reach, with installation grants.
   */
  async function loadGitHubRepositories(client: Api, session: string, account?: string) {
    try {
      const listed = account
        ? await client.accountGithubRepositories(account)
        : await client.githubAuthRepositories(session);
      if (githubAuth.value?.session !== session) return;
      githubAuth.value = {
        ...githubAuth.value,
        repositories: listed.repositories,
        installations: (listed.installations ?? []).map((item) => ({
          account: item.account,
          selection: item.selection,
          settingsUrl: item.settings_url ?? undefined,
        })),
        installUrl: listed.install_url ?? undefined,
        refreshing: false,
        message: undefined,
      };
    } catch (reason) {
      if (githubAuth.value?.session === session)
        githubAuth.value = {
          ...githubAuth.value,
          refreshing: false,
          message: reason instanceof Error ? reason.message : String(reason),
        };
    }
  }

  /** Populate both repository choices when editing an existing GitHub source. */
  async function loadEditingGitHubRepositories(connection: ProviderConnection, current: Project) {
    const credential = (connection.settings.credential as { secret?: unknown } | undefined)?.secret;
    githubAuth.value = undefined;
    if (connection.provider !== 'github' || typeof credential !== 'string' || !credential) return;
    const session = `edit:${connection.id}:${credential}`;
    githubAuth.value = {
      session,
      userCode: '',
      verificationUri: '',
      state: 'authorized',
      account: credential,
      credential,
    };
    await loadGitHubRepositories(new Api(current.apiPath), session, credential);
  }

  /** Re-list after the user granted the app more repositories on GitHub (HS2-27T5WT). */
  async function refreshGitHubRepositories() {
    const target = ticketSourceSetupProject.value,
      current = githubAuth.value;
    if (!target || current?.state !== 'authorized' || current.refreshing) return;
    githubAuth.value = { ...current, refreshing: true };
    await loadGitHubRepositories(new Api(target.apiPath), current.session, current.account);
  }

  /**
   * Add a source in this project with a GitHub account already signed in on this machine (HS2-SM9PM8):
   * no new sign-in, just this project's own repository choice.
   */
  async function useGithubAccount(id: string) {
    const target = ticketSourceSetupProject.value,
      account = providerAccounts.value.find((item) => item.id === id && item.provider === 'github');
    if (!target || !account || githubAuth.value?.state === 'waiting') return;
    // HS2-WV6QCR: base_url is already the full endpoint. Keep it distinct from display origin.
    const endpoint = githubAccountEndpoint(account);
    if ('error' in endpoint) {
      githubAuth.value = undefined;
      providerSettingsError.value = endpoint.error;
      return;
    }
    const session = `account:${id}`,
      enterpriseUrl = endpoint.webOrigin;
    providerSettingsError.value = '';
    githubAuth.value = {
      session,
      userCode: '',
      verificationUri: '',
      state: 'authorized',
      credential: id,
      account: id,
      reusedApiBase: endpoint.apiBase,
      enterprise: Boolean(enterpriseUrl),
      enterpriseUrl,
    };
    await loadGitHubRepositories(new Api(target.apiPath), session, id);
  }

  /**
   * Add a GitLab or Jira source with an account already signed in on this machine (HS2-F5HNJN): its
   * credential reference, Jira email, and site or API base prefill the form, while this project still
   * enters its own project path or key.
   */
  function useProviderAccount(id: string) {
    const kind = providerSetupKind.value;
    if (!kind || kind === 'github' || providerEditingId.value) return;
    if (!providerAccounts.value.some((item) => item.id === id && item.provider === kind)) return;
    providerSettingsError.value = '';
    providerAccountChoice.value = id;
  }

  /** Machine-wide sign-ins and the projects using each (HS2-SM9PM8). */
  async function refreshProviderAccounts(current = dependencies.project()) {
    if (!current) return;
    try {
      providerAccounts.value = await new Api(current.apiPath, '', { trackBusy: false }).accounts();
      providerAccountsError.value = '';
    } catch (reason) {
      providerAccountsError.value = reason instanceof Error ? reason.message : String(reason);
      return;
    }
    for (const account of providerAccounts.value)
      if (account.provider === 'github' && account.managed && !account.identity) void identifyGithubAccount(account.id);
  }

  /**
   * Fetch and save the username of a GitHub sign-in that never stored one, automatically whenever the
   * account list shows it (HS2-NRTH1N): there is no Show username action. Each account is looked up at
   * most once per app session, whether the lookup succeeds or fails, so an unreachable GitHub or a
   * login the server cannot save never turns into a request loop.
   */
  const identifiedAccounts = new Set<string>();
  async function identifyGithubAccount(id: string) {
    const current = dependencies.project();
    if (!current || identifiedAccounts.has(id)) return;
    identifiedAccounts.add(id);
    try {
      await new Api(current.apiPath, '', { trackBusy: false }).identifyAccount(id);
    } catch {
      // The row keeps its credential suffix until the app reloads.
      return;
    }
    await refreshProviderAccounts(current);
  }

  /** Sign out of an account no ticket source uses; the server refuses one still in use. */
  async function signOutProviderAccount(id: string) {
    const current = dependencies.project();
    if (!current || signingOutAccount.value) return;
    signingOutAccount.value = id;
    providerAccountsError.value = '';
    try {
      await new Api(current.apiPath).signOutAccount(id);
      await refreshProviderAccounts(current);
      dependencies.showToast('Signed out.');
    } catch (reason) {
      accountActionFailed('Could not sign out.', reason);
    } finally {
      signingOutAccount.value = undefined;
    }
  }

  function requestUnusedAccountSourceRemoval(accountId: string, sourceId: string) {
    if (removingUnusedAccountSource.value) return;
    if (
      !providerAccounts.value.some(
        (account) =>
          account.id === accountId &&
          account.sources.some((source) => source.connection_id === sourceId && source.projects.length === 0),
      )
    )
      return;
    providerAccountsError.value = '';
    unusedAccountSourceChoice.value = sourceId;
  }

  function cancelUnusedAccountSourceRemoval() {
    if (!removingUnusedAccountSource.value) unusedAccountSourceChoice.value = undefined;
  }

  async function removeUnusedAccountSource(accountId: string, sourceId: string) {
    const current = dependencies.project();
    if (!current || unusedAccountSourceChoice.value !== sourceId || removingUnusedAccountSource.value) return;
    removingUnusedAccountSource.value = sourceId;
    providerAccountsError.value = '';
    try {
      await new Api(current.apiPath).removeUnusedAccountSource(accountId, sourceId);
      unusedAccountSourceChoice.value = undefined;
      await refreshProviderAccounts(current);
      dependencies.showToast('Unused ticket source removed.');
    } catch (reason) {
      accountActionFailed('Could not remove the unused ticket source.', reason);
    } finally {
      removingUnusedAccountSource.value = undefined;
    }
  }

  function cancelGitHubSignIn() {
    const target = ticketSourceSetupProject.value,
      current = githubAuth.value;
    if (target && current?.state === 'waiting') void new Api(target.apiPath).cancelGitHubAuth(current.session);
    closeGitHubPopup();
    if (current?.state === 'waiting') githubAuth.value = { ...current, state: 'cancelled' };
  }

  async function chooseProjectPath(button: Element) {
    projectDialogError.value = '';
    try {
      const input = button.closest('.project-dialog__path')?.querySelector<Control>('input[name="project-root"]');
      if (!input) throw new Error('Could not find the project path field.');
      const result = await localBridge.chooseFolder();
      if (!result.path) return;
      input.value = result.path;
      input.focus();
    } catch (reason) {
      projectDialogError.value = reason instanceof Error ? reason.message : String(reason);
    }
  }

  async function chooseAndOpenProject() {
    error.value = '';
    projectDialogError.value = '';
    try {
      const result = await localBridge.chooseFolder();
      if (result.path) await openProject(result.path);
    } catch (reason) {
      projectDialogError.value = reason instanceof Error ? reason.message : String(reason);
      projectDialogOpen.value = true;
    }
  }

  /** How Local Project continues: the project-tab `+` keeps its native folder chooser and the empty-state
   * Open Project keeps its folder form, so the Local or Remote Project choice adds one step to each
   * existing local flow without replacing it (HS2-BT4KN6). */
  let localProjectFlow: 'form' | 'native' = 'form';

  function openProjectPicker(localFlow: 'form' | 'native' = 'form') {
    error.value = '';
    projectDialogError.value = '';
    unhealthyServerRecovery.value = undefined;
    localProjectFlow = localFlow;
    if (opensProjectsRemotely()) void openRemoteProjectDialog();
    else projectSourceChoiceOpen.value = true;
  }

  function chooseLocalProject() {
    projectSourceChoiceOpen.value = false;
    if (localProjectFlow === 'native') void chooseAndOpenProject();
    else projectDialogOpen.value = true;
  }

  let desktopRemoteDialogRequest: symbol | undefined;

  function clearDesktopRemoteBundle() {
    if (desktopRemoteDialogRequest) {
      desktopRemoteDialogRequest = undefined;
      desktopRemoteBusy.value = false;
    }
    desktopRemoteBundle.value = undefined;
    desktopRemoteError.value = '';
  }

  // Dismissing a form expires its UI request. The host may still finish the registration.
  async function runDesktopRemoteDialogRequest<T>(load: () => Promise<T>, apply: (result: T) => void) {
    if (desktopRemoteBusy.value || !desktopRemoteDialogOpen.value) return;
    const request = Symbol();
    desktopRemoteDialogRequest = request;
    desktopRemoteBusy.value = true;
    desktopRemoteError.value = '';
    try {
      const result = await load();
      if (desktopRemoteDialogRequest === request) apply(result);
    } catch (reason) {
      if (desktopRemoteDialogRequest === request)
        desktopRemoteError.value = reason instanceof Error ? reason.message : String(reason);
    } finally {
      if (desktopRemoteDialogRequest === request) {
        desktopRemoteDialogRequest = undefined;
        desktopRemoteBusy.value = false;
      }
    }
  }

  async function chooseDesktopRemoteBundle() {
    if (!desktopRemoteFormOpen.value) return;
    await runDesktopRemoteDialogRequest(
      () => desktopRemoteChooseBundle(desktopRemoteEditing.value?.id),
      (bundle) => {
        if (!bundle) return;
        desktopRemotePairing.value = undefined;
        if (bundle.origin) desktopRemoteFormDraft.value = { ...desktopRemoteFormDraft.value, address: bundle.origin };
        desktopRemoteBundle.value = bundle;
      },
    );
  }

  async function chooseDesktopRemoteProject(reviewId?: string) {
    clearDesktopRemoteBundle();
    desktopRemoteFormDraft.value = { address: '', label: '' };
    projectSourceChoiceOpen.value = false;
    desktopRemoteDialogOpen.value = true;
    await runDesktopRemoteDialogRequest(listDesktopRemoteServers, (servers) => {
      desktopRemoteServers.value = servers;
      desktopRemoteFormOpen.value = servers.every((server) => server.revoked);
      if (reviewId && servers.some((server) => server.id === reviewId)) editDesktopRemoteServer(reviewId);
    });
  }

  function updateDesktopRemoteDraft(form: HTMLFormElement) {
    const draft = {
      address: (form.elements.namedItem('remote-address') as HTMLInputElement | null)?.value ?? '',
      label: (form.elements.namedItem('remote-label') as HTMLInputElement | null)?.value ?? '',
    };
    desktopRemoteFormDraft.value = draft;
    return draft;
  }

  async function beginDesktopRemotePair(form: HTMLFormElement) {
    if (desktopRemoteBusy.value || !desktopRemoteFormOpen.value) return;
    const { address, label } = updateDesktopRemoteDraft(form);
    const bundle = desktopRemoteBundle.value;
    if (bundle) {
      await runDesktopRemoteDialogRequest(
        () => refreshDesktopRemoteConnection(desktopRemoteRegisterBundle(bundle.handle, address, label)),
        presentDesktopRemoteConnection,
      );
      return;
    }
    const tls = {
      caFile: (form.elements.namedItem('remote-ca-file') as HTMLInputElement | null)?.value || undefined,
      certificateFile: (form.elements.namedItem('remote-cert-file') as HTMLInputElement | null)?.value || undefined,
      keyFile: (form.elements.namedItem('remote-key-file') as HTMLInputElement | null)?.value || undefined,
    };
    await runDesktopRemoteDialogRequest(
      () => desktopRemoteBeginPair(address, label, tls, desktopRemoteEditing.value?.id),
      (pairing) => {
        desktopRemotePairing.value = pairing;
      },
    );
  }

  async function refreshDesktopRemoteConnection(connection: Promise<DesktopRemoteDiscovery>) {
    const discovery = await connection;
    const remembered = desktopRemoteServers.value.filter((server) => server.id !== discovery.remote.id);
    const servers = await listDesktopRemoteServers().catch(() => [...remembered, discovery.remote]);
    return { discovery, servers };
  }

  function presentDesktopRemoteConnection({
    discovery,
    servers,
  }: {
    discovery: DesktopRemoteDiscovery;
    servers: DesktopRemoteServer[];
  }) {
    desktopRemoteDiscovery.value = discovery;
    desktopRemoteServers.value = servers;
    desktopRemotePairing.value = undefined;
    desktopRemoteEditing.value = undefined;
    desktopRemoteFormOpen.value = false;
    clearDesktopRemoteBundle();
    desktopRemoteFormDraft.value = { address: '', label: '' };
  }

  async function finishDesktopRemotePair() {
    const pending = desktopRemotePairing.value;
    if (!pending || !desktopRemoteFormOpen.value) return;
    await runDesktopRemoteDialogRequest(
      () => refreshDesktopRemoteConnection(desktopRemoteFinishPair(pending.handle)),
      presentDesktopRemoteConnection,
    );
  }

  async function discoverDesktopRemoteServer(id: string) {
    if (desktopRemoteBusy.value) return;
    desktopRemoteBusy.value = true;
    desktopRemoteError.value = '';
    try {
      desktopRemoteDiscovery.value = await desktopRemoteDiscover(id);
    } catch (reason) {
      desktopRemoteError.value = reason instanceof Error ? reason.message : String(reason);
      desktopRemoteServers.value = await listDesktopRemoteServers().catch(() => desktopRemoteServers.value);
    } finally {
      desktopRemoteBusy.value = false;
    }
  }

  function editDesktopRemoteServer(id: string) {
    clearDesktopRemoteBundle();
    const editing = desktopRemoteServers.value.find((server) => server.id === id);
    desktopRemoteEditing.value = editing;
    desktopRemoteFormDraft.value = { address: editing?.origin ?? '', label: editing?.label ?? '' };
    desktopRemoteFormOpen.value = true;
    desktopRemotePairing.value = undefined;
  }

  /** Open the Remote project dialog on one server's review form, to pair it again (HS2-4B0KSD). */
  async function reviewDesktopRemoteServer(id: string) {
    await chooseDesktopRemoteProject(id);
  }

  function showDesktopRemoteForm() {
    clearDesktopRemoteBundle();
    desktopRemoteEditing.value = undefined;
    desktopRemoteFormDraft.value = { address: '', label: '' };
    desktopRemoteFormOpen.value = true;
  }

  function cancelDesktopRemoteForm() {
    clearDesktopRemoteBundle();
    desktopRemoteFormOpen.value = false;
    desktopRemoteEditing.value = undefined;
    desktopRemotePairing.value = undefined;
    desktopRemoteFormDraft.value = { address: '', label: '' };
  }

  function closeDesktopRemoteDialog() {
    cancelDesktopRemoteForm();
    desktopRemoteDialogOpen.value = false;
  }

  async function openDesktopRemoteCheckout(checkoutId: string) {
    const binding = desktopRemoteDiscovery.value?.remote;
    if (!binding || desktopRemoteBusy.value) return;
    desktopRemoteBusy.value = true;
    desktopRemoteError.value = '';
    try {
      const remote = await desktopRemoteOpen(binding.id, checkoutId);
      const opened: Extract<ProjectOpenResult, { ok: true }> = {
        ok: true,
        project: remote,
        providers: await new Api(remote.apiPath).providers().catch(() => []),
      };
      await wireOpenedProject(remote.root, opened);
      await activateOpenedProject(remote);
      desktopRemoteDialogOpen.value = false;
      dependencies.startPermissionUpdates();
      dependencies.syncProjectChangeStreams();
    } catch (reason) {
      desktopRemoteError.value = reason instanceof Error ? reason.message : String(reason);
    } finally {
      desktopRemoteBusy.value = false;
    }
  }

  /**
   * Opens a checkout of an already paired remote host as a tab, without the Remote Project dialog,
   * and returns it (HS2-4JTETR). A tab already open for it is returned as is. Throws when the host
   * refuses or cannot be reached.
   */
  async function openRemoteHostCheckout(bindingId: string, checkoutId: string): Promise<Project> {
    const existing = projects.value.find((project) => {
      const remote = parseRemoteProjectId(project.id);
      return remote?.bindingId === bindingId && remote.checkoutId === checkoutId;
    });
    if (existing) return existing;
    const remote = await desktopRemoteOpen(bindingId, checkoutId);
    await wireOpenedProject(remote.root, {
      ok: true,
      project: remote,
      providers: await new Api(remote.apiPath).providers().catch(() => []),
    });
    dependencies.startPermissionUpdates();
    dependencies.syncProjectChangeStreams();
    return projects.value.find((project) => project.id === remote.id) ?? remote;
  }

  /**
   * The name a paired host gives one of its checkouts, `null` when the host lists no such checkout,
   * or `undefined` when the host cannot be asked (HS2-4JTETR).
   */
  async function remoteHostCheckoutName(bindingId: string, checkoutId: string): Promise<string | null | undefined> {
    try {
      const discovery = await desktopRemoteDiscover(bindingId);
      // A host that lists no checkouts at all (unreachable or unapproved) cannot say either way.
      if (!discovery.checkouts) return undefined;
      return discovery.checkouts.find((item) => item.id === checkoutId)?.name ?? null;
    } catch {
      return undefined;
    }
  }

  async function removeDesktopRemoteServer(id: string, revision: number) {
    if (desktopRemoteBusy.value) return;
    desktopRemoteBusy.value = true;
    desktopRemoteError.value = '';
    try {
      await desktopRemoteRemove(id, revision);
      const removed = projects.value.filter((project) => parseRemoteProjectId(project.id)?.bindingId === id);
      projects.value = projects.value.filter((project) => parseRemoteProjectId(project.id)?.bindingId !== id);
      if (removed.some((project) => project.id === selectedProjectId.value)) {
        selectedProjectId.value = '';
        if (projects.value[0]) await activateOpenedProject(projects.value[0]);
      }
      desktopRemoteServers.value = await listDesktopRemoteServers();
      if (desktopRemoteDiscovery.value?.remote.id === id) desktopRemoteDiscovery.value = undefined;
    } catch (reason) {
      desktopRemoteError.value = reason instanceof Error ? reason.message : String(reason);
    } finally {
      desktopRemoteBusy.value = false;
    }
  }

  async function openRemoteProjectDialog() {
    remoteProjectError.value = '';
    remoteProjectLoading.value = true;
    remoteProjectDialogOpen.value = true;
    try {
      remoteProjectCheckouts.value = await localBridge.checkouts();
    } catch {
      // The dialog's error region is the surfacing; no console-only diagnostics (HS2-313JET).
      remoteProjectError.value =
        'Could not load the projects open on the Hot Sheet server. Check the connection to the server and try again.';
    } finally {
      remoteProjectLoading.value = false;
    }
  }

  async function openRemoteCheckout(root: string) {
    remoteProjectDialogOpen.value = false;
    await openProject(root);
  }

  return {
    projectDialogOpen,
    projectDialogError,
    remoteProjectDialogOpen,
    remoteProjectCheckouts,
    remoteProjectLoading,
    remoteProjectError,
    projectSourceChoiceOpen,
    desktopRemoteDialogOpen,
    desktopRemoteFormOpen,
    desktopRemoteServers,
    desktopRemoteEditing,
    desktopRemoteDiscovery,
    desktopRemotePairing,
    desktopRemoteBundle,
    desktopRemoteFormDraft,
    desktopRemoteBusy,
    desktopRemoteError,
    unhealthyServerRecovery,
    unhealthyServerRecoveryBusy,
    hs1MigrationProject,
    hs1MigrationBusy,
    hs1MigrationError,
    migrationJobsByRoot,
    migrationConnectionErrors,
    migrationJobDetails,
    migrationJobs,
    ticketSourceSetupProject,
    ticketSourceSetupError,
    providerConnections,
    providerSetupKind,
    providerEditingId,
    providerAccounts,
    providerAccountsError,
    signingOutAccount,
    unusedAccountSourceChoice,
    removingUnusedAccountSource,
    refreshProviderAccounts,
    signOutProviderAccount,
    requestUnusedAccountSourceRemoval,
    cancelUnusedAccountSourceRemoval,
    removeUnusedAccountSource,
    useGithubAccount,
    providerAccountChoice,
    useProviderAccount,
    providerSettingsBusy,
    providerRemovingId,
    requestProjectSourceRemoval,
    setProjectDefaultSource,
    setProjectSourceColor,
    relinkProjectGitSource,
    setProjectGitTicketPrefix,
    requestProviderRemoval,
    cancelProviderRemoval,
    removeExternalProvider,
    toggleProviderDisabled,
    refreshGitHubRepositories,
    loadEditingGitHubRepositories,
    chooseGitHubEnterprise,
    copyGitHubCode,
    reopenGitHubSignIn,
    providerSettingsError,
    githubAuth,
    ticketSourceSetupNavigation,
    createdGitTicketStore,
    ticketSourceRemoteBusy,
    ticketSourceRemoteError,
    projectRestoreFailures,
    selectedProjectRestoreRoot,
    projectsPendingActivation,
    isProjectOpening: (projectId: string) => projectsOpening.has(projectId),
    /** A restored project's remembered startup position, when it was registered by startup restore. */
    projectRestoreRank: (id: string) => restoreRanks.get(id),
    /** A project-strip drag re-ranked the strip: later registrations land by the new ranks (HS2-76EZFJ). */
    setProjectRestoreRanks: (ranks: Iterable<readonly [string, number]>) => {
      for (const [id, rank] of ranks) restoreRanks.set(id, rank);
    },
    hs1SourceIdentity,
    retainProjectRestoreFailure,
    wireOpenedProject,
    presentOpenedProjectSetup,
    activateOpenedProject,
    openProject,
    retryProjectRestore,
    recoverUnhealthyProjectServer,
    chooseHs1TicketStore,
    importHs1Project,
    removeOldHs1Data,
    createProjectGitSource,
    connectCreatedGitRemote,
    refreshProviderConnections,
    saveExternalProvider,
    startGitHubSignIn,
    cancelGitHubSignIn,
    chooseProjectPath,
    chooseAndOpenProject,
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
    reviewDesktopRemoteServer,
    showDesktopRemoteForm,
    cancelDesktopRemoteForm,
    openDesktopRemoteCheckout,
    removeDesktopRemoteServer,
    openRemoteProjectDialog,
    openRemoteHostCheckout,
    remoteHostCheckoutName,
    openRemoteCheckout,
  };
}
