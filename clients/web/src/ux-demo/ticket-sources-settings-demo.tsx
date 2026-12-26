import { CatalogExample } from '@kerfjs/ui/catalog';
import { signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { wireContextMenuDismissal } from '../components/context-menu-dismissal';
import { wireSettingsSelection } from '../components/settings-selection-interactions';
import { TicketSourcesSettings } from '../components/ticket-sources-settings';
import { TICKET_SOURCES_SETTINGS_PAGE } from '../components/ticket-sources-settings-menu';
import { revealContextPopupMenu, type TriggeredMenuState } from '../context-menu-position';
import { EMPTY_SETTINGS_SELECTION, type SettingsSelection } from '../settings-selection';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';
import type { DemoModule } from './demo-module';
import { DEMO_PROJECT_SOURCES } from './fixtures';

/** The Connected Sources example's selection and open menu (HS2-PWVG2Q), over the production wiring. */
const selection = signal<SettingsSelection>(EMPTY_SETTINGS_SELECTION),
  menu = signal<TriggeredMenuState | undefined>(undefined);

const listedIds = () => DEMO_PROJECT_SOURCES.map((source) => source.connectionId);

export function TicketSourcesSettingsDemo() {
  return (
    <>
      <CatalogExample label="Connected Sources">
        <TicketSourcesSettings sources={DEMO_PROJECT_SOURCES} selectedIds={selection.value.ids} menu={menu.value} />
      </CatalogExample>
      <CatalogExample label="Several Selected">
        <TicketSourcesSettings sources={DEMO_PROJECT_SOURCES} selectedIds={listedIds().slice(1)} />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from setup-settings-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-sources-settings': {
      catalogExamples: true,
      Demo: TicketSourcesSettingsDemo,
      reset: () => {
        selection.value = EMPTY_SETTINGS_SELECTION;
        menu.value = undefined;
      },
    },
  },
  wire: (root) => {
    const scope = createScope();
    // The production selection wiring over the demo's own selection and menu signals (HS2-PWVG2Q).
    scope.add(
      wireSettingsSelection(root, {
        items: listedIds,
        selection: () => selection.value,
        select: (_page, next) => {
          selection.value = next;
        },
        openMenu: (_page, at) => {
          menu.value = at;
          revealContextPopupMenu(SETTINGS_SELECTION_MENU_SURFACE, at, root);
        },
        currentPage: () => TICKET_SOURCES_SETTINGS_PAGE,
      }),
    );
    scope.add(
      wireContextMenuDismissal(root, [
        {
          surface: SETTINGS_SELECTION_MENU_SURFACE,
          isOpen: () => Boolean(menu.value),
          stateToken: () => menu.value,
          close: () => {
            menu.value = undefined;
          },
          hide: true,
        },
      ]),
    );
    return () => {
      scope.dispose();
    };
  },
};
