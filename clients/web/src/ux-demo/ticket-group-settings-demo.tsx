import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { wireContextMenuDismissal } from '../components/context-menu-dismissal';
import { wireSettingsSelection } from '../components/settings-selection-interactions';
import type { TicketGroupMergeDialogState } from '../components/ticket-group-merge-dialog';
import {
  TICKET_GROUP_SETTINGS_PAGE,
  TicketGroupSettings,
  type TicketGroupSettingsProps,
} from '../components/ticket-group-settings';
import { wireTicketGroupSettings } from '../components/ticket-group-settings-interactions';
import { revealContextPopupMenu, type TriggeredMenuState } from '../context-menu-position';
import type { CheckoutGroupSummary } from '../server-response-parsers';
import { EMPTY_SETTINGS_SELECTION, type SettingsSelection } from '../settings-selection';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { syncSettingsControls } from './settings-controls';

/** Synthetic groups for Project Settings › Ticket groups (HS2-GXKX1Q, Design v6). */
const group = (id: string, name: string, count: number, duplicate = false): CheckoutGroupSummary => ({
  id,
  name,
  count,
  named: true,
  legacy: false,
  duplicate,
});
/** A legacy group: its stored name is its value (HS2-9KZSD4, HS2-9MDX5N). */
const legacyGroup = (name: string, count: number): CheckoutGroupSummary => ({
  id: name,
  name,
  count,
  named: true,
  legacy: true,
  duplicate: false,
});
const launchGroup = group('01M7P6A000', 'Launch readiness', 18),
  designGroup = group('01M7P6B000', 'Design system', 7);
const LIST = [launchGroup, designGroup, group('01M7P6C000', 'Research', 3), group('01M7P6D000', 'Future work', 0)];
const LEGACY = [legacyGroup('Board drag', 4), legacyGroup('Search syntax', 2), ...LIST.slice(0, 2)];
const STATES = {
  list: { label: 'Groups', groups: LIST },
  // HS2-9MDX5N: legacy group names remain, so the notice offers Migrate Groups….
  legacy: { label: 'Legacy Names', groups: LEGACY },
  legacyOne: { label: 'One Legacy Name', groups: [legacyGroup('Board drag', 4), ...LIST.slice(0, 2)] },
  legacyBusy: { label: 'Legacy Names, Migration Running', groups: LEGACY, busyGroups: ['Board drag', 'Search syntax'] },
  legacyFailed: {
    label: 'Legacy Names, Migration Failed',
    groups: LEGACY,
    migrationError: 'Migrating groups failed: the ticket store is locked by another writer.',
  },
  duplicates: {
    label: 'Duplicate Names',
    groups: [
      group('01M7P6A000', 'Launch readiness', 18, true),
      group('01M7P6E000', 'Launch readiness', 3, true),
      group('01M7P6D000', 'Future work', 0),
    ],
  },
  selected: { label: 'One Selected', groups: LIST, selected: ['01M7P6B000'] },
  multiple: { label: 'Several Selected', groups: LIST, selected: ['01M7P6A000', '01M7P6C000'] },
  busy: { label: 'Merge Running', groups: LIST, busyGroups: ['01M7P6A000', '01M7P6C000'] },
  // HS2-1S8MTK: another project's change runs, so this project's Merge and Delete wait with its reason.
  elsewhere: {
    label: 'Change Running in Another Project',
    groups: LIST,
    selected: ['01M7P6B000'],
    busyReason: 'Wait for the group change in Alpha to finish.',
  },
  error: { label: 'Read Failed', groups: LIST, error: 'Could not read the ticket groups: the server is unreachable.' },
  empty: { label: 'No Groups', groups: [] },
  loading: { label: 'Loading', groups: undefined },
} as const satisfies Record<
  string,
  {
    label: string;
    groups?: readonly CheckoutGroupSummary[];
    busyGroups?: readonly string[];
    busyReason?: string;
    selected?: readonly string[];
    error?: string;
    migrationError?: string;
  }
>;
type DemoState = keyof typeof STATES;

/** The group list, static, for the SettingsWorkspace demo's Ticket groups category (HS2-ECXFFG). */
export function ticketGroupSettingsWorkspaceFixture(): TicketGroupSettingsProps {
  return { groups: LIST };
}

export const ticketGroupSettingsDemo = {
  state: signal<DemoState>('list'),
  merge: signal<TicketGroupMergeDialogState | undefined>(undefined),
  /** The rows' selection and the open selection menu (HS2-BR75V8, HS2-CK4088). */
  selection: signal<SettingsSelection>(EMPTY_SETTINGS_SELECTION),
  menu: signal<TriggeredMenuState | undefined>(undefined),
  event: signal(''),
};

/** A state preset's selection. */
const presetSelection = (state: DemoState): SettingsSelection => {
  const preset = STATES[state],
    selected = 'selected' in preset ? preset.selected : undefined;
  return selected ? { ids: selected, anchor: selected[0] } : EMPTY_SETTINGS_SELECTION;
};

export function resetTicketGroupSettingsDemo(root?: ParentNode): void {
  ticketGroupSettingsDemo.state.value = 'list';
  ticketGroupSettingsDemo.merge.value = undefined;
  ticketGroupSettingsDemo.selection.value = EMPTY_SETTINGS_SELECTION;
  ticketGroupSettingsDemo.menu.value = undefined;
  ticketGroupSettingsDemo.event.value = '';
  if (root) syncSettingsControls(root, 'ticket-group-settings', { values: { state: 'list' } });
}

export function TicketGroupSettingsSettings() {
  return (
    <DemoSettingsForm settings="ticket-group-settings">
      <Select
        name="state"
        label="State"
        value={ticketGroupSettingsDemo.state.value}
        choices={Object.entries(STATES).map(([value, { label }]) => ({ value, label }))}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** The settings page over fixtures; its commands report what production would do. */
export function TicketGroupSettingsDemo() {
  const state: {
    groups?: readonly CheckoutGroupSummary[];
    busyGroups?: readonly string[];
    busyReason?: string;
    error?: string;
    migrationError?: string;
  } = STATES[ticketGroupSettingsDemo.state.value];
  return (
    <>
      <CatalogExample label="Ticket Groups" viewport={{ width: 'full' }}>
        <TicketGroupSettings
          groups={state.groups}
          busyGroups={state.busyGroups}
          busyReason={state.busyReason}
          error={state.error}
          migrationError={state.migrationError}
          selectedIds={ticketGroupSettingsDemo.selection.value.ids}
          menu={ticketGroupSettingsDemo.menu.value}
        />
      </CatalogExample>
      <DemoEvent>{ticketGroupSettingsDemo.event.value}</DemoEvent>
    </>
  );
}

/** The Merge into… dialog over the fixture groups, opened from the list or the dialog demo (HS2-3QQK5Q). */
export const ticketGroupMergeDemoState = (): TicketGroupMergeDialogState => ({
  groups: [{ id: launchGroup.id, name: launchGroup.name, count: launchGroup.count }],
  destinations: LIST.slice(1).map(({ id, name }) => ({ id, name })),
  into: designGroup.id,
  session: Date.now(),
});

const name = (id: string) => LIST.find((item) => item.id === id)?.name ?? id;
const names = (ids: readonly string[]) => ids.map((id) => `“${name(id)}”`).join(', ');
const shownGroups = () =>
  (STATES[ticketGroupSettingsDemo.state.value] as { groups?: readonly CheckoutGroupSummary[] }).groups ?? [];

function wireTicketGroupSettingsDemo(root: HTMLElement): () => void {
  const scope = createScope();
  const report = (message: string) => {
    ticketGroupSettingsDemo.event.value = message;
  };
  scope.add(
    wireTicketGroupSettings(root, {
      newGroup: () => {
        report('New group: opens the New Group dialog.');
      },
      viewTickets: (id) => {
        report(`View tickets: shows the tickets in “${name(id)}”.`);
      },
      rename: (id) => {
        report(`Rename: opens Rename Group for “${name(id)}”.`);
      },
      merge: (id) => {
        const source = LIST.find((item) => item.id === id) ?? launchGroup;
        ticketGroupSettingsDemo.merge.value = {
          ...ticketGroupMergeDemoState(),
          groups: [{ id: source.id, name: source.name, count: source.count }],
          destinations: LIST.filter((item) => item.id !== source.id).map(({ id: value, name: label }) => ({
            id: value,
            name: label,
          })),
        };
        report(`Merge into: opens the Merge dialog for “${source.name}”.`);
      },
      remove: (id) => {
        report(`Delete group: asks to confirm deleting “${name(id)}”.`);
      },
      mergeSelected: () => {
        const ids = ticketGroupSettingsDemo.selection.value.ids;
        report(`Merge Groups: opens the Merge dialog to merge ${names(ids)} into one of them.`);
      },
      removeSelected: () => {
        report(`Delete Groups: asks once to confirm deleting ${names(ticketGroupSettingsDemo.selection.value.ids)}.`);
      },
      migrate: () => {
        const legacy = shownGroups().filter((item) => item.legacy);
        report(
          `Migrate Groups: asks once to confirm, then gives ${legacy.map((item) => `“${item.name}”`).join(', ')} group ids.`,
        );
      },
      chooseMergeDestination: (id) => {
        const dialog = ticketGroupSettingsDemo.merge.value;
        if (dialog) ticketGroupSettingsDemo.merge.value = { ...dialog, into: id };
      },
      submitMerge: () => {
        const dialog = ticketGroupSettingsDemo.merge.value;
        ticketGroupSettingsDemo.merge.value = undefined;
        if (dialog)
          report(
            `Merge: moves ${names(dialog.groups.filter((item) => item.id !== dialog.into).map((item) => item.id))} into “${name(dialog.into)}” and removes ${dialog.groups.length > 2 ? 'them' : 'it'}.`,
          );
      },
      cancelMerge: () => {
        ticketGroupSettingsDemo.merge.value = undefined;
        report('Merge cancelled.');
      },
    }),
  );
  // The production selection wiring over the demo's own selection and menu signals (HS2-BR75V8).
  scope.add(
    wireSettingsSelection(root, {
      items: () => shownGroups().map((item) => item.id),
      selection: () => ticketGroupSettingsDemo.selection.value,
      select: (_page, next) => {
        ticketGroupSettingsDemo.selection.value = next;
      },
      openMenu: (_page, at) => {
        ticketGroupSettingsDemo.menu.value = at;
        revealContextPopupMenu(SETTINGS_SELECTION_MENU_SURFACE, at, root);
      },
      currentPage: () => TICKET_GROUP_SETTINGS_PAGE,
      open: (_page, id) => {
        report(`Double-click: shows the tickets in “${name(id)}”.`);
      },
    }),
  );
  scope.add(
    wireContextMenuDismissal(root, [
      {
        surface: SETTINGS_SELECTION_MENU_SURFACE,
        isOpen: () => Boolean(ticketGroupSettingsDemo.menu.value),
        stateToken: () => ticketGroupSettingsDemo.menu.value,
        close: () => {
          ticketGroupSettingsDemo.menu.value = undefined;
        },
        hide: true,
      },
    ]),
  );
  scope.add(
    delegate(root, 'change', '[data-settings="ticket-group-settings"] [name="state"]', (_event, target) => {
      const value = (target as FormControl).value;
      if (!Object.hasOwn(STATES, value)) return;
      ticketGroupSettingsDemo.state.value = value as DemoState;
      ticketGroupSettingsDemo.selection.value = presetSelection(value as DemoState);
      ticketGroupSettingsDemo.menu.value = undefined;
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** Project Settings › Ticket groups (HS2-GXKX1Q); its wiring also drives the Merge into… dialog entry. */
export const demoModule: DemoModule = {
  entries: {
    'ticket-group-settings': {
      catalogExamples: true,
      Demo: TicketGroupSettingsDemo,
      Settings: TicketGroupSettingsSettings,
      reset: resetTicketGroupSettingsDemo,
    },
  },
  wire: wireTicketGroupSettingsDemo,
};
