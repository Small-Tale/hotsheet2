import { effect, type Signal } from 'kerfjs';

import { Api } from '../api';
import { projectActionItems } from '../components/orchestration-project-actions';
import { orchestrationProjectPanel } from '../components/orchestration-project-detail';
import type { OrchestrationSettingsProps } from '../components/orchestration-settings';
import type { OrchestrationTemplateEditorProps } from '../components/orchestration-template-editor';
import { templateSettingsRows } from '../components/orchestration-template-settings';
import { ORCHESTRATION_TEMPLATES_SETTINGS_PAGE } from '../components/orchestration-template-settings-menu';
import type { ProjectGeneralSettingsProps } from '../components/project-general-settings';
import type { SettingsCategory } from '../components/settings-navigation';
import type { SidebarPanelParts } from '../components/sidebar-panel';
import type { Choose, Confirm } from '../confirmation';
import type { Project } from '../interactions/types';
import {
  type AddChoice,
  addChoices,
  hostedSiteSources,
  type OrchestrationProjectRow,
  projectRows,
  resourceSuggestions,
  siteChoicesByProject,
  usablePolicyTools,
} from '../orchestration-settings-model';
import { orchestrationProjectAddDisabledReason } from '../orchestration-settings-selection';
import { isRemoteProjectId } from '../remote-projects/identity';
import { EMPTY_SETTINGS_SELECTION } from '../settings-selection';
import { setSettingsSelection, settingsSelectionMenuOf, settingsSelectionOf } from '../settings-selection-state';
import { systemsMachineForDestination } from '../systems-model';
import { createOrchestrationSettings } from './orchestration-settings';
import { createOrchestrationTemplateEditing } from './orchestration-template-editing';

/** Live application bindings Settings → General and Settings → Orchestration read (HS2-W27N1D). */
export interface OrchestrationSettingsSurfaceDependencies {
  projects: { readonly value: readonly Project[] };
  project: () => Project | undefined;
  viewMode: { readonly value: string };
  selectedSettingsCategory: Signal<SettingsCategory>;
  confirm: Confirm;
  /** HS2-E9VVQF: + Add Project's duplicate question. */
  choose?: Choose;
  openProjectPicker: () => void;
  openFlowBusy: () => boolean;
  /** Show an open project's tab. */
  selectProjectTab: (projectId: string) => void;
  /** Show the Settings view of the current tab. */
  showSettings: () => void;
  /** Show an open project's terminal in its drawer. */
  openTerminalInProject: (key: string) => void;
  hasTerminal: (key: string) => boolean;
  /** HS2-1X1TXC: each tool's reported models feed its Models control. */
  aiTools: () => readonly { id: string; models?: readonly { id: string }[] }[];
  toolLabel: (tool: string) => string;
  showInspector: () => void;
  /** Reviewed remote server names by registration id. */
  remoteServerLabels: () => Promise<Record<string, string>>;
  /** HS2-1K6122: the app's toast, for each change's outcome. */
  showToast?: (message: string) => void;
  /** HS2-1XCW6N: the person acting, for the template routes' actor. */
  personId?: () => string;
}

/**
 * Wires the Project Type and Orchestration settings controller into the application: what it reads
 * while a category shows, the categories the navigator lists, and the props of the workspace and the
 * inspector. Reads happen when a category shows and on the project's `orchestration_changed` events.
 */
export function createOrchestrationSettingsSurface(dependencies: OrchestrationSettingsSurfaceDependencies) {
  const { projects, project, viewMode, selectedSettingsCategory } = dependencies;
  const settings = createOrchestrationSettings({
    api: (projectId) => {
      const open = projects.value.find((item) => item.id === projectId);
      return open ? new Api(open.apiPath, '') : undefined;
    },
    openProjects: () => projects.value.map((item) => ({ id: item.id, name: item.name })),
    confirm: dependencies.confirm,
    choose: dependencies.choose,
    openProjectPicker: dependencies.openProjectPicker,
    openFlowBusy: dependencies.openFlowBusy,
    activateProject: (projectId) => {
      // Open Another Project… returns here: the orchestration project's settings, where the new row shows.
      dependencies.selectProjectTab(projectId);
      dependencies.showSettings();
      selectedSettingsCategory.value = 'orchestration';
    },
    showTerminal: (projectId, terminalId) => {
      if (!dependencies.hasTerminal(`${projectId}:${terminalId}`)) return false;
      dependencies.openTerminalInProject(`${projectId}:${terminalId}`);
      return true;
    },
    hasTerminal: (projectId, terminalId) => dependencies.hasTerminal(`${projectId}:${terminalId}`),
    knownTools: () => dependencies.aiTools().map((tool) => tool.id),
    showInspector: dependencies.showInspector,
    // HS2-H9ZRQM: a chosen project and the Templates selection exclude each other.
    projectChosen: (projectId) => {
      setSettingsSelection(projectId, ORCHESTRATION_TEMPLATES_SETTINGS_PAGE, EMPTY_SETTINGS_SELECTION);
    },
    notify: dependencies.showToast,
  });

  // HS2-1XCW6N: Settings › Orchestration › Templates and its editor.
  const templates = createOrchestrationTemplateEditing({
    api: (projectId) => {
      const open = projects.value.find((item) => item.id === projectId);
      return open ? new Api(open.apiPath, '') : undefined;
    },
    personId: dependencies.personId ?? (() => 'person'),
    confirm: dependencies.confirm,
    notify: dependencies.showToast,
  });

  /**
   * The project's type: the latest read here, else the one read while the project opened (HS2-AMCSKS),
   * so the Orchestration category and view are in place on the first paint. `undefined` when neither.
   */
  const knownOrchestrationProject = (projectId: string): boolean | undefined => {
    const type =
      settings.types.value[projectId]?.view?.project_type ??
      projects.value.find((item) => item.id === projectId)?.projectType;
    return type ? type === 'orchestration' : undefined;
  };
  const orchestrationProject = (projectId: string | undefined) =>
    Boolean(projectId && knownOrchestrationProject(projectId));

  /** The category Settings shows: Orchestration falls back to General once the project is Software. */
  function settingsCategory(): SettingsCategory {
    const selected = selectedSettingsCategory.value;
    return selected === 'orchestration' && !orchestrationProject(project()?.id) ? 'project-general' : selected;
  }

  let typeKey = '';
  effect(() => {
    const current = project(),
      key = current && viewMode.value === 'settings' ? `${current.id}:${current.apiPath}` : '';
    if (key === typeKey) return;
    typeKey = key;
    if (current && key) void settings.loadType(current.id);
  });
  let orchestrationKey = '';
  effect(() => {
    const current = project(),
      key =
        current &&
        viewMode.value === 'settings' &&
        selectedSettingsCategory.value === 'orchestration' &&
        orchestrationProject(current.id)
          ? `${current.id}:${current.apiPath}`
          : '';
    if (key === orchestrationKey) return;
    orchestrationKey = key;
    if (current && key) {
      void settings.loadSettings(current.id);
      void templates.load(current.id);
      void settings.loadRemoteLabels(dependencies.remoteServerLabels);
    }
  });
  effect(() => {
    dependencies.openFlowBusy();
    settings.noteOpenFlow();
  });

  /** The project's `orchestration_changed` event, an orchestrated session's change, or a resync. */
  function changed(current: Project) {
    const showing = viewMode.value === 'settings' && project()?.id === current.id;
    settings.changed(current.id, {
      type: showing,
      orchestration: showing && settingsCategory() === 'orchestration',
    });
    // HS2-1XCW6N: a template checked in or retired elsewhere shows in the list.
    if (showing && settingsCategory() === 'orchestration') void templates.load(current.id);
  }

  function projectGeneral(projectId: string): ProjectGeneralSettingsProps {
    const state = settings.types.value[projectId];
    return {
      projectType: state?.view?.project_type,
      activeProjects: state?.view?.active_projects,
      loading: state?.loading,
      saving: state?.saving,
      message: state?.message,
    };
  }

  /** HS2-DXAB4K: the server a project open from another server is served by, as + Add Project names it. */
  function servedBy(current: Project): string | undefined {
    return isRemoteProjectId(current.id) ? (current.remoteHost ?? 'the server') : undefined;
  }

  /** The Add a Site props for the rows of a project's Settings → Orchestration (HS2-E9VVQF, HS2-89YNGN). */
  function siteProps(
    current: Project,
    rows: OrchestrationProjectRow[],
    choices: AddChoice[],
  ): Pick<OrchestrationSettingsProps, 'siteChoices' | 'showAllSites' | 'hostedSites'> {
    const state = settings.settings.value[current.id];
    // HS2-E9VVQF: a project served here offers Add a Site on each project row. HS2-89YNGN: one open from
    // another server offers that server's open checkouts of the same ticket store.
    if (isRemoteProjectId(current.id)) {
      if (!state?.hosted) return {};
      const hosted = hostedSiteSources(state.hosted, servedBy(current) ?? 'the server');
      return {
        siteChoices: siteChoicesByProject(
          rows,
          hosted.choices,
          hosted.stores,
          state.manifest,
          state.bindings,
          Boolean(state.showAllSites),
        ),
        showAllSites: Boolean(state.showAllSites),
        hostedSites: true,
      };
    }
    return {
      siteChoices: siteChoicesByProject(
        rows,
        choices,
        state?.stores ?? {},
        state?.manifest,
        state?.bindings ?? {},
        Boolean(state?.showAllSites),
      ),
      showAllSites: Boolean(state?.showAllSites),
    };
  }

  function addChoicesOf(current: Project): AddChoice[] {
    const state = settings.settings.value[current.id];
    return addChoices(
      projects.value.map((item) => ({ id: item.id, name: item.name })),
      current.id,
      state?.bindings ?? {},
      state?.manifest,
      settings.remoteLabels.value,
    );
  }

  /** Why a project open from another server cannot add projects now: its open projects could not be read. */
  function hostedUnavailableReason(current: Project): string | undefined {
    const state = settings.settings.value[current.id];
    return isRemoteProjectId(current.id) && state?.hosted === undefined && state?.hostedError
      ? `Could not read the projects open on ${current.remoteHost ?? 'the server'}. ${state.hostedError}`
      : undefined;
  }

  /** HS2-H9ZRQM: why the workspace toolbar's Add Project… pill is disabled, or undefined when it may add. */
  function projectAddDisabledReason(current: Project): string | undefined {
    return orchestrationProjectAddDisabledReason({
      loading: settings.settings.value[current.id]?.loading ?? true,
      unavailableReason: hostedUnavailableReason(current),
    });
  }

  function orchestration(current: Project): OrchestrationSettingsProps {
    const state = settings.settings.value[current.id],
      labels = settings.remoteLabels.value,
      rows = projectRows(state?.manifest, state?.bindings ?? {}, labels, state?.sites, servedBy(current), current.id),
      choices = addChoicesOf(current);
    return {
      rows,
      choices,
      ...siteProps(current, rows, choices),
      // HS2-M1T6KN: the Projects tree's chosen row and each person's closed project groups.
      ownerId: current.id,
      selectedNode: settings.selectedNodes.value[current.id],
      collapsedGroups: settings.collapsedGroups.value,
      openTabs: projects.value.map((item) => item.id),
      selectedTarget: settings.selected.value[current.id],
      // HS2-H9ZRQM: the toolbar "…"'s menu while it is open over the chosen project.
      selectionMenu: settingsSelectionMenuOf(current.id, ORCHESTRATION_TEMPLATES_SETTINGS_PAGE),
      loading: state?.loading ?? true,
      busy: state?.busy,
      message: state?.message,
      // HS2-92FJXM: a project open from another server adds that server's open projects.
      ...(isRemoteProjectId(current.id)
        ? {
            hostedChoices: (state?.hosted ?? []).map((choice) => ({
              checkoutId: choice.checkout_id,
              name: choice.name,
              added: choice.added,
            })),
            hostedServer: current.remoteHost ?? 'the server',
            unavailableReason: hostedUnavailableReason(current),
          }
        : {}),
      policy: { draft: state?.draft, toolLabel: dependencies.toolLabel },
      templates: (() => {
        const list = templates.lists.value[current.id];
        return {
          rows: templateSettingsRows(list?.templates ?? []),
          loading: list?.loading ?? true,
          error: list?.error,
          busy: list?.busy,
          // HS2-0HST1D: the Templates selection and its open menu.
          selectedIds: settingsSelectionOf(current.id, ORCHESTRATION_TEMPLATES_SETTINGS_PAGE).ids,
          menu: settingsSelectionMenuOf(current.id, ORCHESTRATION_TEMPLATES_SETTINGS_PAGE),
        };
      })(),
    };
  }

  /** HS2-1XCW6N: the declared active projects, which a template step may run in. */
  function declaredProjects(projectId: string): Array<{ target_id: string; label: string }> {
    return (settings.settings.value[projectId]?.manifest?.targets ?? [])
      .filter((target) => target.state === 'active')
      .map((target) => ({ target_id: target.target_id, label: target.label }));
  }

  /** HS2-1XCW6N: the open template editor's props, or undefined while none is open. */
  function templateEditor(): OrchestrationTemplateEditorProps | undefined {
    const state = templates.editor.value;
    if (!state) return undefined;
    return {
      state,
      projects: declaredProjects(state.projectId),
      tools: dependencies.aiTools().map((tool) => ({ id: tool.id, label: dependencies.toolLabel(tool.id) })),
    };
  }

  /** Add a Site's choices by project row, or undefined where none can be added. */
  function siteChoicesOf(current: Project, rows: OrchestrationProjectRow[], target: string) {
    const choices = siteProps(current, rows, addChoicesOf(current)).siteChoices;
    return choices ? (choices[target] ?? []) : undefined;
  }

  /** The inspector while Settings → Orchestration shows a selected project. */
  function inspector(current: Project): SidebarPanelParts | undefined {
    if (settingsCategory() !== 'orchestration') return undefined;
    const target = settings.selected.value[current.id];
    if (!target) return undefined;
    const state = settings.settings.value[current.id],
      rows = projectRows(
        state?.manifest,
        state?.bindings ?? {},
        settings.remoteLabels.value,
        undefined,
        servedBy(current),
        current.id,
      ),
      row = rows.find((item) => item.targetId === target),
      // HS2-D4G81Q: every site of the target's project, with what each machine is.
      siteProject = state?.sites?.projects.find((item) => item.sites.some((site) => site.target_id === target)),
      detail = settings.details.value[`${current.id}:${target}`],
      policy = state?.policy?.policy;
    if (!row) return undefined;
    return orchestrationProjectPanel({
      targetId: target,
      label: row.label,
      where: row.where,
      binding: state?.bindings[target],
      detail,
      sessions: (detail?.sessions ?? []).map((session) => ({
        session,
        showable: Boolean(settings.sessionTab(current.id, session)),
        busy: Boolean(state?.busy.includes(session.session_id)),
      })),
      claimNamespaces: [
        ...new Set(
          (policy?.placement?.resources ?? [])
            .filter((entry) => entry.target_id === target)
            .flatMap((entry) => entry.resources.map((resource) => resource.namespace)),
        ),
      ],
      removing: Boolean(state?.busy.includes(target)),
      // HS2-M1T6KN: the same actions as the row's context menu in the Projects tree.
      actions: projectActionItems(row, {
        tabOpen: Boolean(row.tabProjectId && projects.value.some((item) => item.id === row.tabProjectId)),
        busy: Boolean(state?.busy.includes(target)),
        projectLabel: row.siteOf ? rows.find((item) => item.targetId === row.siteOf)?.label : undefined,
        siteChoices: siteChoicesOf(current, rows, target),
        showAllSites: Boolean(state?.showAllSites),
        adding: Boolean(state?.busy.includes('add')),
        hostedSites: isRemoteProjectId(current.id),
      }),
      policyTools: usablePolicyTools(
        policy,
        dependencies.aiTools().map((tool) => tool.id),
      ),
      // HS2-SYZB33: another site's coordination sessions start on its project's home.
      homeLabel: row.siteOf ? rows.find((item) => item.targetId === row.siteOf)?.label : undefined,
      sites: (siteProject?.sites ?? []).map((site) => ({
        targetId: site.target_id,
        label: site.label,
        where: rows.find((item) => item.targetId === site.target_id)?.place ?? '',
        home: site.project,
      })),
      // HS2-JF3EA3: the machine Open in Systems selects.
      systemsMachineId: systemsMachineForDestination(state?.bindings[target]?.destination, current.id),
      // HS2-1X1TXC: the models each tool reports here, for its Models control.
      toolModels: Object.fromEntries(
        dependencies.aiTools().map((tool) => [tool.id, (tool.models ?? []).map((model) => model.id)]),
      ),
      // HS2-NPAZQW: the declared resources (the policy's and those held here) and their patterns.
      resourceChoices: resourceSuggestions(policy, detail?.capacity?.claims ?? [], []),
      toolLabel: dependencies.toolLabel,
    });
  }

  return {
    settings,
    templates,
    templateEditor,
    declaredProjects,
    settingsCategory,
    orchestrationProject,
    knownOrchestrationProject,
    changed,
    projectGeneral,
    orchestration,
    projectAddDisabledReason,
    inspector,
  };
}

export type OrchestrationSettingsSurface = ReturnType<typeof createOrchestrationSettingsSurface>;
