import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { AI_BACKUP_SETTINGS_PAGE } from '../components/ai-backup-providers-menu';
import { AiToolSettings } from '../components/ai-tool-settings';
import { wireContextMenuDismissal } from '../components/context-menu-dismissal';
import { wireSettingsSelection } from '../components/settings-selection-interactions';
import { TicketViewAction } from '../components/ticket-view-action';
import { revealContextPopupMenu, type TriggeredMenuState } from '../context-menu-position';
import { EMPTY_SETTINGS_SELECTION, pruneSettingsSelection, type SettingsSelection } from '../settings-selection';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';
import type { DemoModule } from './demo-module';
import { demoAiTools } from './project-sidebar-demo';

const orderedTools = [
  ...demoAiTools,
  ...demoAiTools.slice(0, 1).flatMap((tool) => [
    { ...tool, id: 'gemini', display_name: 'Gemini' },
    { ...tool, id: 'qwen', display_name: 'Qwen' },
  ]),
];
const ORDERED_BACKUPS = ['qwen', 'claude'];
/** The Ordered Backups example's selection and open menu (HS2-ZXPBRX), over the production wiring. */
const selection = signal<SettingsSelection>(EMPTY_SETTINGS_SELECTION),
  menu = signal<TriggeredMenuState | undefined>(undefined);

export function AiToolSettingsDemo() {
  return (
    <>
      <CatalogExample label="Backup Configured">
        <AiToolSettings
          tools={demoAiTools}
          selection={{ tool: 'codex', fallback_tools: ['claude'], model: 'gpt-5.6', effort: 'high' }}
          saveError="The server refused the requested AI defaults."
        />
      </CatalogExample>
      <CatalogExample label="Add Backup">
        <List gap="m">
          {/* The workspace toolbar's Add Backup Provider… pill (HS2-ZXPBRX), above the page it opens the dialog of. */}
          <TicketViewAction action={{ kind: 'add-backup-provider' }} />
          <AiToolSettings tools={demoAiTools} selection={{ tool: 'codex', model: 'gpt-5.6' }} />
        </List>
      </CatalogExample>
      {/* Reorderable, selectable backup rows: right-click or Shift+F10 opens the selection menu, and a
          provider is left to add (HS2-83KTJF, HS2-CKEHAW, HS2-ZXPBRX). */}
      <CatalogExample label="Ordered Backups">
        <AiToolSettings
          tools={orderedTools}
          selection={{ tool: 'codex', fallback_tools: ORDERED_BACKUPS, model: 'gpt-5.6' }}
          selectedIds={pruneSettingsSelection(selection.value, ORDERED_BACKUPS).ids}
          menu={menu.value}
        />
      </CatalogExample>
      <CatalogExample label="Every Provider Used">
        <List gap="m">
          <TicketViewAction
            action={{
              kind: 'add-backup-provider',
              disabledReason: 'Every installed AI provider is already the default or a backup.',
            }}
          />
          <AiToolSettings
            tools={demoAiTools}
            selection={{ tool: 'codex', fallback_tools: ['claude'], model: 'gpt-5.6' }}
            selectedIds={['claude']}
          />
        </List>
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q. Its wiring is
 * the production settings selection over the Ordered Backups example (HS2-ZXPBRX).
 */
export const demoModule: DemoModule = {
  entries: {
    'ai-tool-settings': {
      catalogExamples: true,
      Demo: AiToolSettingsDemo,
      reset: () => {
        selection.value = EMPTY_SETTINGS_SELECTION;
        menu.value = undefined;
      },
    },
  },
  wire: (root) => {
    const scope = createScope();
    scope.add(
      wireSettingsSelection(root, {
        items: () => ORDERED_BACKUPS,
        selection: () => pruneSettingsSelection(selection.value, ORDERED_BACKUPS),
        select: (_page, next) => {
          selection.value = next;
        },
        openMenu: (_page, at) => {
          menu.value = at;
          revealContextPopupMenu(SETTINGS_SELECTION_MENU_SURFACE, at, root);
        },
        currentPage: () => AI_BACKUP_SETTINGS_PAGE,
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
