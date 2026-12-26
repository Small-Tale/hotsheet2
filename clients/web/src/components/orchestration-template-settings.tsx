import { Badge } from '@kerfjs/ui/badge';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Text } from '@kerfjs/ui/text';
import { LayoutTemplate } from 'lucide';

import type { TriggeredMenuState } from '../context-menu-position';
import { SETTINGS_SELECTION_ACTIONS } from '../interaction-attrs/settings-selection';
import { templateSummary } from '../orchestration-template-editor';
import {
  ORCHESTRATION_TEMPLATES_SETTINGS_PAGE,
  OrchestrationTemplateSettingsMenu,
} from './orchestration-template-settings-menu';
import { SettingsItemList } from './settings-item-list';

/** One checked-in template as the settings list shows it. */
export interface TemplateSettingsRow {
  templateId: string;
  name: string;
  description: string;
  retired: boolean;
  /** "2 inputs · 3 steps · version 4". */
  summary: string;
}

export interface OrchestrationTemplateSettingsProps {
  rows?: readonly TemplateSettingsRow[];
  loading?: boolean;
  /** A read failure, in words. */
  error?: string;
  /** Templates with a retire on its way. */
  busy?: readonly string[];
  /** The selected template ids (HS2-0HST1D). */
  selectedIds?: readonly string[];
  /** The open selection menu's position, while it is open. */
  menu?: TriggeredMenuState;
}

/** The settings rows of the server's template list: active templates first, each group by name. */
export function templateSettingsRows(templates: readonly Record<string, unknown>[]): TemplateSettingsRow[] {
  return templates
    .flatMap((template) => {
      const id = typeof template.template_id === 'string' ? template.template_id : '';
      if (!id) return [];
      return [
        {
          templateId: id,
          name: typeof template.name === 'string' && template.name.trim() ? template.name : id,
          description: typeof template.description === 'string' ? template.description : '',
          retired: template.state === 'retired',
          summary: templateSummary(template),
        },
      ];
    })
    .sort((a, b) => Number(a.retired) - Number(b.retired) || a.name.localeCompare(b.name));
}

const templateIcon = <LucideIcon icon={LayoutTemplate} name="layout-template" />;

/**
 * HS2-1XCW6N: Settings › Orchestration › Templates. The checked-in plan templates Use Template… applies.
 * Rows select like any settings list (HS2-0HST1D, HS2-JK2XD0): a double-click opens the visual editor,
 * and right-click, Shift+F10 or the workspace toolbar's "…" open the selection menu (Edit Template…,
 * Retire Template…). The toolbar's New Template… pill opens a blank one.
 */
export function OrchestrationTemplateSettings({
  rows = [],
  loading = false,
  error,
  busy = [],
  selectedIds = [],
  menu,
}: OrchestrationTemplateSettingsProps) {
  const selected = new Set(selectedIds),
    selectedRows = rows.filter((row) => selected.has(row.templateId));
  return (
    <section aria-label="Templates" data-component="orchestration-template-settings">
      <List gap="m">
        <List gap="xs">
          <Text variant="h2" size="large" flush>
            Templates
          </Text>
          <Text tone="quiet" flush>
            Use Template… in the Orchestration view applies these. They are checked in with the project at
            .hotsheet2/orchestration-templates.json.
          </Text>
        </List>
        {error ? (
          <Text tone="danger" size="compact" role="alert" flush>
            {error}
          </Text>
        ) : null}
        {loading && rows.length === 0 ? (
          <SettingsItemList density="multiline">
            <ListItem label="Loading" placeholder />
          </SettingsItemList>
        ) : rows.length === 0 ? (
          <EmptyState
            icon={templateIcon}
            title="No templates yet."
            detail="Create one with New Template…, or save a goal’s plan with Save a Goal as Template… in Use Template…."
            rootAttributes={{ 'data-orchestration-templates-empty': '' }}
          />
        ) : (
          <SettingsItemList density="multiline" rootAttributes={{ 'data-orchestration-template-list': '' }}>
            {rows.map((row) => (
              <ListItem
                action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
                itemId={row.templateId}
                multiline
                pressed={selected.has(row.templateId)}
                accessibleLabel={row.name}
                label={row.name}
                description={[row.summary, row.description].filter(Boolean).join(' · ')}
                status={
                  row.retired ? (
                    <Badge tone="neutral" appearance="quiet" size="compact">
                      Retired
                    </Badge>
                  ) : undefined
                }
                icon={templateIcon}
                iconTile="neutral"
                busy={busy.includes(row.templateId)}
                rootAttributes={{
                  'data-orchestration-template': row.templateId,
                  'data-settings-selectable': 'true',
                  'data-settings-page': ORCHESTRATION_TEMPLATES_SETTINGS_PAGE,
                  'data-settings-item-id': row.templateId,
                }}
              />
            ))}
          </SettingsItemList>
        )}
      </List>
      {menu && selectedRows.length > 0 ? (
        <OrchestrationTemplateSettingsMenu
          x={menu.x}
          y={menu.y}
          selected={selectedRows.map((row) => ({
            templateId: row.templateId,
            name: row.name,
            retired: row.retired,
            busy: busy.includes(row.templateId),
          }))}
        />
      ) : null}
    </section>
  );
}
