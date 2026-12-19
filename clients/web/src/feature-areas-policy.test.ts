import { readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { afterEach, describe, expect, it } from 'vitest';

import { NoteCard } from './components/note-card';
import { projectSidebarPanel, type ProjectSidebarProps } from './components/project-sidebar';
import { SETTINGS_CATEGORY_FEATURES } from './components/settings-navigation';
import { TerminalDrawer } from './components/terminal-drawer';
import { INSPECTOR_TAB_FEATURES } from './components/ticket-inspector';
import { TicketRowContextMenu } from './components/ticket-row-context-menu';
import {
  allFeaturesOn,
  FEATURE_AREAS,
  type FeatureId,
  featureSettings,
  featureSettingsView,
  isFeatureId,
  resetFeatureSettings,
  VIEW_MODE_FEATURES,
} from './feature-areas';
import { KEYBOARD_SHORTCUTS } from './keyboard-shortcuts';
import { defined } from './test-defined';

/**
 * HS2-3GJZGG policy: every non-core entry point belongs to a registered feature area. A new strip
 * button, view-switcher choice, settings category, inspector tab, keyboard shortcut, popup-menu item
 * (row menu, note actions, New Drawer Item) or project sidebar section (HS2-0F8V45) fails here
 * until it is either added to the core list below (with a reason in review) or tagged with a
 * registered feature (`data-feature`, or the registry map its kind uses). The Features page and
 * docs/06-clients.md §6.12 list the areas.
 */
const SRC = resolve(__dirname);
const read = (path: string) => readFileSync(join(SRC, path), 'utf8');

/** Core entry points: always shown, never listed on the Features page. */
const CORE = {
  shortcuts: [
    'open-search',
    'undo',
    'redo',
    'toggle-left-sidebar',
    'toggle-right-sidebar',
    'toggle-bottom-drawer',
    'view-list',
    'view-board',
    'view-notifications',
    'view-settings',
    'select-all-tickets',
    'copy-tickets',
    'cut-tickets',
    'paste-tickets',
    'new-ticket',
    'move-selection-up',
    'move-selection-down',
    'activate',
    'dismiss',
    'tab-previous',
    'tab-next',
    'tab-first',
    'tab-last',
    'close-tab',
    'reorder-tab-left',
    'reorder-tab-right',
    'project-tab-previous',
    'project-tab-next',
    'drawer-tab-previous',
    'drawer-tab-next',
    'clear-terminal',
    'gallery-previous',
    'gallery-next',
    'gallery-toggle-playback',
    // Minimizing a ticket reader is core reader behavior (HS2-Q8WF64).
    'minimize-ticket-reader',
  ],
  // HS2-DR0ZSQ: Systems holds the machine facts the core orchestration inspector showed.
  stripModes: ['systems'],
  // Orchestration is shown only for an Orchestration project (HS2-J89JC7), not a feature area.
  viewModes: ['list', 'board', 'orchestration', 'notifications', 'settings'],
  settingsCategories: [
    'project-general',
    'orchestration',
    'sources',
    'milestones',
    // HS2-Q60S9A: core; only its built-in Group new tickets row follows auto-grouping.
    'automation',
    'ai',
    'guidance',
    // HS2-6HNKGA: Ticket guidance is core like Project guidance; no feature switch hides it.
    'ticket-guidance',
    'lifecycle',
    'terminals',
    'permissions',
    'development-strategy',
    // HS2-VXGJTD: core; the CLI configures claim backends on every install, so the web twin is too.
    'claim-backends',
    // HS2-9DHKTF: core; `hotsheet-cli remote-change` configures it on every install, so the web twin is too.
    'remote-change',
    'general',
    'accounts',
    'notifications',
    'terminal-memory',
    'devices',
    'projects',
    'keyboard',
    'features',
  ],
  inspectorTabs: ['info', 'attachments'],
  // HS2-0F8V45: popup-menu items by label (a trailing parenthetical, such as the current note type, is
  // dropped). Field-value choices (category, priority, status values) are values, not entry points.
  rowMenuItems: [
    'Restore from Trash',
    'Reopen Ticket',
    'Verified',
    'Toggle Up Next',
    'Open ticket',
    'Copy ticket ID',
    'Set Milestone…',
    'Change category',
    'Change priority',
    'Change Status',
    'Close ticket…',
    'Add tag',
    'Remove tag',
    'Duplicate ticket',
    'Create follow-up',
    'Move to Backlog',
    'Archive ticket',
    'Delete ticket',
  ],
  noteMenuItems: ['Change Type', 'Link as Feedback Response', 'Edit Timeline Summary'],
  drawerNewItems: ['Terminal', 'AI shell'],
  // HS2-0F8V45: project sidebar sections, by the component (or Kerf ListItem label / Button action)
  // projectSidebarPanel renders. The Views section is core; only its Add view control is gated.
  // HS2-5528EM removed the Milestones row; Settings › Milestones is the milestone surface.
  sidebarSections: ['ProjectSummary', 'ViewNavigation'],
} as const;

/** Project sidebar sections (HS2-0F8V45): each gated one names its feature; every one names a marker. */
const SIDEBAR_SECTIONS: Readonly<Record<string, { feature?: FeatureId; marker: string }>> = {
  ProjectSummary: { marker: 'data-component="project-summary"' },
  ViewNavigation: { marker: 'data-component="view-navigation"' },
  HostResourceSummary: { feature: 'live-activity', marker: 'data-host-resource-summary=' },
  ProjectLiveSection: { feature: 'live-activity', marker: 'data-component="project-live-section"' },
  HostStatsPage: { feature: 'live-activity', marker: 'data-host-stats-page=' },
  RepositorySummary: { feature: 'repository-status', marker: 'data-component="repository-summary"' },
  CommandNavigation: { feature: 'commands', marker: 'data-component="command-navigation"' },
  DriveControl: { feature: 'drive', marker: 'data-component="drive-control"' },
  DriveOptionsMenu: { feature: 'drive', marker: 'data-context-menu="drive-options"' },
  'Button openConversation': { feature: 'ai-chat', marker: 'data-action="open-conversation"' },
};

/**
 * Row-menu items the caller gates (HS2-0F8V45): the ticket view surface passes the prop that reveals
 * each tagged item only while its feature is on.
 */
const ROW_MENU_CALLER_GATES: Readonly<Partial<Record<FeatureId, RegExp>>> = {
  'not-working': /notWorkingAction:[^\n]*featureOn\('not-working'\)/,
  'ticket-groups': /group:\s*!standalone && featureOn\('ticket-groups'\)/,
  'auto-grouping': /automatic: featureOn\('auto-grouping'\)/,
};

interface MenuEntry {
  label: string;
  feature?: string;
}

/**
 * The items of one rendered Kerf PopupMenu: from `root` (an attribute on the menu's root) to the
 * next popup menu, or the whole markup. Field-value choices (`data-context-value`) are skipped.
 */
function popupMenuEntries(markup: string, root?: string): MenuEntry[] {
  let region = markup;
  if (root !== undefined) {
    const start = markup.indexOf(root);
    if (start < 0) return [];
    // Search past the root's own opening tag, which may carry the popup-menu marker itself.
    const next = markup.indexOf('data-component="popup-menu"', markup.indexOf('>', start));
    region = markup.slice(start, next < 0 ? undefined : next);
  }
  return [
    ...region.matchAll(
      /<button([^>]*class="kui-popup-menu__item"[^>]*)>.*?<span class="kui-popup-menu__item-label">(.*?)<\/span>/gs,
    ),
  ]
    .filter(([, tag]) => !defined(tag).includes('data-context-value='))
    .map(([, tag, label]) => ({
      label: defined(label).replace(/ \(.*\)$/s, ''),
      feature: /data-feature="([\w-]+)"/.exec(defined(tag))?.[1],
    }));
}

/** Entries that are neither core nor tagged with a registered feature, or that are both. */
function unclassifiedEntries(entries: readonly MenuEntry[], core: readonly string[]): string[] {
  return entries
    .filter(({ label, feature }) => core.includes(label) === (feature !== undefined && isFeatureId(feature)))
    .map(({ label, feature }) => (feature ? `${label} (${feature})` : label));
}

/**
 * The sections projectSidebarPanel renders: every app component it imports from a sibling module,
 * plus its Kerf ListItems (by label) and Buttons (by action).
 */
function sidebarSectionNames(source: string): string[] {
  const body = source.slice(
    source.indexOf('export function projectSidebarPanel('),
    source.indexOf('export function ProjectSidebar('),
  );
  const local = new Set(
    [...source.matchAll(/import \{([^}]+)\} from '\.\/[\w-]+';/g)].flatMap((match) =>
      defined(match[1])
        .split(',')
        .map((name) => name.trim())
        .filter((name) => /^[A-Z]/.test(name)),
    ),
  );
  const names = [...body.matchAll(/<([A-Z]\w*)\b(?=([^>]*))/g)].flatMap(([, tag = '', attributes = '']) => {
    if (local.has(tag)) return [tag];
    if (tag === 'ListItem') return [`ListItem ${/^\s*label="([^"]+)"/.exec(attributes)?.[1] ?? '?'}`];
    if (tag === 'Button') return [`Button ${/^\s*action=\{[\w.]*?(\w+)\.value\}/.exec(attributes)?.[1] ?? '?'}`];
    return [];
  });
  return [...new Set(names)];
}

const SIDEBAR_PROPS: ProjectSidebarProps = {
  completedToday: 1,
  inProgress: 2,
  completionTrend: [0, 1],
  branch: 'main',
  unpushed: 0,
  uncommitted: 1,
  views: [{ id: 'all', label: 'All Tickets', icon: 'all' }],
  selectedViewId: 'all',
  commandGroupLabel: 'Commands',
  commands: [{ id: 'test', label: 'Test', color: '#3b82f6', icon: 'test' }],
  commandGroupExpanded: true,
  driveRunning: false,
  driveTool: 'codex',
  driveOptionsOpen: true,
  driveTools: [],
  openCount: 7,
  upNextCount: 3,
  activeCount: 2,
  page: 'host-stats',
  live: {
    callouts: [],
    hostIsRemote: false,
    host: {
      hostName: 'Synthetic host',
      hasReport: true,
      report: { ageMs: 1_000, current: true },
      cpu: { status: 'live', percent: 42, valueText: '42%' },
      memory: { status: 'live', percent: 66, valueText: '66%' },
      cpuTrend: [],
    },
  },
};

const sidebarMarkup = () => {
  const panel = projectSidebarPanel(SIDEBAR_PROPS);
  return `${String(panel.content)}${String(panel.footer)}`;
};
const rowMenu = () =>
  String(
    TicketRowContextMenu({
      x: 0,
      y: 0,
      status: 'completed',
      verifyAction: true,
      notWorkingAction: true,
      reopenAction: true,
      closeAction: true,
      canCreateFollowUp: true,
      milestone: {},
      allInTrash: true,
      group: { groups: [], removable: true },
    }),
  );
const noteMenu = () =>
  String(
    NoteCard({
      id: 'synthetic-note',
      kind: 'regular',
      author: 'Codex',
      time: 'Now',
      body: 'Synthetic body',
      repairable: true,
    }),
  );
const drawerMenu = () =>
  String(
    TerminalDrawer({
      projectId: 'project',
      projectName: 'Project',
      sessions: [],
      width: 900,
      height: 320,
      fitAcross: 2,
      fitHigh: 2,
      selectedId: 'grid',
    }),
  );
const allFeaturesOff = () => featureSettingsView(Object.fromEntries(FEATURE_AREAS.map((area) => [area.id, false])));
const allButOff = (id: FeatureId) => featureSettingsView({ ...allFeaturesOn().effective, [id]: false });

function sources(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return entry.name === 'ux-demo' ? [] : sources(path);
    return /\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name) ? [path] : [];
  });
}

describe('feature areas policy (HS2-3GJZGG)', () => {
  afterEach(() => {
    resetFeatureSettings();
  });

  it('tags every popup-menu item that is not core with a registered feature (HS2-0F8V45)', () => {
    featureSettings.value = allFeaturesOn();
    const menus = [
      { name: 'row menu', entries: popupMenuEntries(rowMenu()), core: CORE.rowMenuItems },
      {
        name: 'note actions',
        entries: popupMenuEntries(noteMenu(), 'data-note-actions-menu'),
        core: CORE.noteMenuItems,
      },
      {
        name: 'new drawer item',
        entries: popupMenuEntries(drawerMenu(), 'data-terminal-drawer-create'),
        core: CORE.drawerNewItems,
      },
    ];
    for (const { name, entries, core } of menus) {
      expect(entries.length, name).toBeGreaterThan(core.length);
      expect(unclassifiedEntries(entries, core), name).toEqual([]);
      // Every core entry is still offered, so the core list cannot go stale.
      expect(
        core.filter((label) => !entries.some((entry) => entry.label === label)),
        name,
      ).toEqual([]);
    }
  });

  it('hides every tagged note-actions and New Drawer Item entry with its feature off (HS2-0F8V45)', () => {
    featureSettings.value = allFeaturesOff();
    expect(popupMenuEntries(noteMenu(), 'data-note-actions-menu')).toEqual(
      CORE.noteMenuItems.map((label) => ({ label, feature: undefined })),
    );
    expect(popupMenuEntries(drawerMenu(), 'data-terminal-drawer-create')).toEqual(
      CORE.drawerNewItems.map((label) => ({ label, feature: undefined })),
    );
  });

  it('gates every tagged row-menu item at its caller (HS2-0F8V45)', () => {
    featureSettings.value = allFeaturesOn();
    const surface = read('features/ticket-view-surface.tsx');
    const tagged = new Set(popupMenuEntries(rowMenu()).flatMap((entry) => (entry.feature ? [entry.feature] : [])));
    expect(tagged.size).toBeGreaterThan(0);
    for (const feature of tagged) {
      const gate = ROW_MENU_CALLER_GATES[feature as FeatureId];
      expect(gate, `row menu feature ${feature} has no caller gate`).toBeDefined();
      expect(gate?.test(surface), `row menu caller gate for ${feature}`).toBe(true);
    }
  });

  it('classifies every project sidebar section as core or gated by its feature (HS2-0F8V45)', () => {
    const sections = sidebarSectionNames(read('components/project-sidebar.tsx'));
    expect(sections.length).toBeGreaterThan(6);
    for (const section of sections) {
      const entry = SIDEBAR_SECTIONS[section];
      expect(entry, `sidebar section ${section} is not classified`).toBeDefined();
      const core = (CORE.sidebarSections as readonly string[]).includes(section);
      expect(core !== (entry?.feature !== undefined), `sidebar section ${section}`).toBe(true);
    }
    expect(Object.keys(SIDEBAR_SECTIONS).sort()).toEqual([...sections].sort());

    const shown = () => {
      const markup = sidebarMarkup();
      return Object.keys(SIDEBAR_SECTIONS).filter((section) =>
        markup.includes(defined(SIDEBAR_SECTIONS[section]).marker),
      );
    };
    featureSettings.value = allFeaturesOn();
    expect(shown()).toEqual(Object.keys(SIDEBAR_SECTIONS));
    for (const feature of new Set(Object.values(SIDEBAR_SECTIONS).flatMap((entry) => entry.feature ?? []))) {
      featureSettings.value = allButOff(feature);
      expect(shown(), `sidebar with ${feature} off`).toEqual(
        Object.keys(SIDEBAR_SECTIONS).filter((section) => defined(SIDEBAR_SECTIONS[section]).feature !== feature),
      );
    }
    featureSettings.value = allFeaturesOff();
    expect(shown()).toEqual([...CORE.sidebarSections]);
  });

  it('reports an untagged menu item and an unclassified sidebar section (HS2-0F8V45 fixtures)', () => {
    const item = (label: string, attributes = '') =>
      `<button ${attributes}type="button" class="kui-popup-menu__item" role="menuitem"><span class="kui-popup-menu__icon"></span><span class="kui-popup-menu__item-label">${label}</span></button>`;
    const menu = `<div data-component="popup-menu" data-synthetic-menu="">${[
      item('Open ticket'),
      item('Shiny new thing'),
      item('Gated thing', 'data-feature="drive" '),
      item('Unknown area', 'data-feature="not-a-feature" '),
      item('Open ticket twice', 'data-feature="drive" '),
      item('Bug', 'data-context-value="bug" '),
    ].join('')}</div><div data-component="popup-menu">${item('Other menu')}</div>`;
    const entries = popupMenuEntries(menu, 'data-synthetic-menu');
    expect(entries.map((entry) => entry.label)).toEqual([
      'Open ticket',
      'Shiny new thing',
      'Gated thing',
      'Unknown area',
      'Open ticket twice',
    ]);
    expect(unclassifiedEntries(entries, ['Open ticket', 'Open ticket twice'])).toEqual([
      'Shiny new thing',
      'Unknown area (not-a-feature)',
      'Open ticket twice (drive)',
    ]);
    expect(popupMenuEntries(menu, 'data-missing-menu')).toEqual([]);

    const source = [
      "import { ShinySection } from './shiny-section';",
      "import { type ProjectSummaryProps, ProjectSummary } from './project-summary';",
      'export function projectSidebarPanel(props) {',
      '  return (<List><ProjectSummary /><ShinySection /><ListItem label="Extra" /><ListItem icon={x} />',
      '    <Button action={ACTIONS.newThing.value} /><Text>Plain</Text></List>);',
      '}',
      'export function ProjectSidebar(props) {}',
    ].join('\n');
    const names = sidebarSectionNames(source);
    expect(names).toEqual(['ProjectSummary', 'ShinySection', 'ListItem Extra', 'ListItem ?', 'Button newThing']);
    expect(names.filter((name) => !(name in SIDEBAR_SECTIONS))).toEqual([
      'ShinySection',
      'ListItem Extra',
      'ListItem ?',
      'Button newThing',
    ]);
  });

  it('lists the same ids, groups and defaults as the server registry', () => {
    const rust = readFileSync(resolve(SRC, '../../../crates/hotsheet-ticketing/src/features.rs'), 'utf8');
    const autoGrouping = /pub const AUTO_GROUPING: &str = "([^"]+)";/.exec(rust)?.[1] ?? '';
    const named = rust.replaceAll('feature(AUTO_GROUPING,', `feature("${autoGrouping}",`);
    const server = [...named.matchAll(/feature\("([^"]+)", FeatureGroup::(\w+), (true|false)\)/g)].map((match) => ({
      id: match[1],
      group: defined(match[2]).toLowerCase(),
      defaultOn: match[3] === 'true',
    }));
    expect(server).toEqual(FEATURE_AREAS.map(({ id, group, defaultOn }) => ({ id, group, defaultOn })));
  });

  it('tags every keyboard shortcut that is not core with a registered feature', () => {
    for (const shortcut of KEYBOARD_SHORTCUTS) {
      const core = (CORE.shortcuts as readonly string[]).includes(shortcut.id);
      expect(core !== (shortcut.feature !== undefined), `shortcut ${shortcut.id}`).toBe(true);
    }
  });

  it('tags every view-switcher choice that is not core with a registered feature', () => {
    // The segmented switcher's modes and the compact overflow menu's mode list.
    const source = read('components/workspace-controls.tsx');
    const controls = [
      source.slice(
        source.indexOf('function workspaceModeChoices('),
        source.indexOf('return (', source.indexOf('function workspaceModeChoices(')),
      ),
      source.slice(source.indexOf("label: 'Show List View'") - 80, source.indexOf('const overflowIcon')),
    ].join('\n');
    const choices = new Set(
      [...controls.matchAll(/\{ value: '([\w-]+)'(?: as const)?, label:/g)].map((match) => match[1]),
    );
    expect(choices.size).toBeGreaterThan(4);
    for (const mode of choices) {
      const core = (CORE.viewModes as readonly string[]).includes(defined(mode));
      expect(core !== defined(mode) in VIEW_MODE_FEATURES, `view ${mode}`).toBe(true);
    }
  });

  it('tags every settings category that is not core with a registered feature', () => {
    const navigation = read('components/settings-navigation.tsx');
    const union = /export type SettingsCategory =([^;]+);/.exec(navigation)?.[1] ?? '';
    const categories = [...union.matchAll(/'([\w-]+)'/g)].map((match) => match[1]);
    expect(categories.length).toBeGreaterThan(10);
    for (const category of categories) {
      const core = (CORE.settingsCategories as readonly string[]).includes(defined(category));
      const feature = (SETTINGS_CATEGORY_FEATURES as Record<string, string | undefined>)[defined(category)];
      expect(core !== (feature !== undefined), `settings category ${category}`).toBe(true);
    }
  });

  it('tags every inspector tab that is not core with a registered feature', () => {
    const inspector = read('components/ticket-inspector.tsx');
    const union = /export type InspectorTab =([^;]+);/.exec(inspector)?.[1] ?? '';
    for (const tab of [...union.matchAll(/'([\w-]+)'/g)].map((match) => match[1])) {
      const core = (CORE.inspectorTabs as readonly string[]).includes(defined(tab));
      const feature = (INSPECTOR_TAB_FEATURES as Record<string, string | undefined>)[defined(tab)];
      expect(core !== (feature !== undefined), `inspector tab ${tab}`).toBe(true);
    }
  });

  it('tags every project-strip dashboard button that is not core with its feature', () => {
    const strip = read('components/project-strip-actions.tsx');
    const buttons = [...strip.matchAll(/<button[^>]*?data-shell-mode="(\w+)"[^>]*?>/gs)];
    expect(buttons.length).toBeGreaterThan(0);
    for (const [button, mode] of buttons) {
      const core = (CORE.stripModes as readonly string[]).includes(defined(mode));
      expect(core !== /data-feature="[\w-]+"/.test(button), `strip button ${mode}`).toBe(true);
    }
  });

  it('gates every statistics opener on its feature (HS2-CB0QBX)', () => {
    // A component that renders an open-project-stats control consults statsOpenerEnabled, or (the
    // ProjectSummary tile) takes an `interactive` prop its callers set from it.
    const openers = sources(`${SRC}/components`).filter((path) =>
      /NAVIGATION_AND_TABS_ACTIONS\.openProjectStats/.test(readFileSync(path, 'utf8')),
    );
    expect(openers.length).toBeGreaterThan(3);
    for (const path of openers) {
      const source = readFileSync(path, 'utf8');
      expect(/statsOpenerEnabled|statsOpenerProps|interactive = true/.test(source), path).toBe(true);
    }
    for (const path of sources(`${SRC}/components`)) {
      const source = readFileSync(path, 'utf8');
      for (const [summary] of source.matchAll(/<ProjectSummary\b[^>]*?\/>/gs))
        expect(/interactive=\{/.test(summary), `${path} ProjectSummary`).toBe(true);
    }
  });

  it('names only registered features in data-feature attributes, and gates every registered feature', () => {
    const all = sources(SRC)
      .map((path) => readFileSync(path, 'utf8'))
      .join('\n');
    const named = [...all.matchAll(/data-feature(?:="|': ')([\w-]+)/g), ...all.matchAll(/featureOn\('([\w-]+)'/g)].map(
      (match) => match[1],
    );
    for (const id of named) expect(isFeatureId(defined(id)), `unregistered feature ${id}`).toBe(true);
    const mapped = [
      ...Object.values(VIEW_MODE_FEATURES),
      ...Object.values(SETTINGS_CATEGORY_FEATURES),
      ...Object.values(INSPECTOR_TAB_FEATURES),
      ...KEYBOARD_SHORTCUTS.flatMap((shortcut) => (shortcut.feature ? [shortcut.feature] : [])),
      // A dashboard shell mode, gated through shellModeFeature.
      'project-stats',
    ];
    for (const area of FEATURE_AREAS)
      expect(named.includes(area.id) || mapped.includes(area.id), `feature ${area.id} gates nothing`).toBe(true);
  });
});
