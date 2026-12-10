import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { uiColor } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListActionRow } from '@kerfjs/ui/list-action-row';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import type { PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { CircleOff, Ellipsis, Pencil, RotateCcw, Trash2 } from 'lucide';

import { TICKET_GUIDANCE_ACTIONS } from '../interaction-attrs/ticket-guidance';
import { settingScopeLabel, settingScopeWhere } from '../setting-scopes';
import { ticketGuidanceResetLabel, type TicketGuidanceRow } from '../ticket-guidance';
import { settingScopeBadge } from './setting-scope-control';

export interface TicketGuidanceSettingsProps {
  /** The category and tag rows; undefined until the first read answers. */
  rows?: { readonly categories: readonly TicketGuidanceRow[]; readonly tags: readonly TicketGuidanceRow[] };
  /** A failed read's or write's message, shown with the last rows. */
  error?: string;
  failed?: 'read' | 'write';
  /** A row action's write is running; the rows' actions wait for it. */
  saving?: boolean;
  /** This machine's name for `Only on …` and `All projects on …`. */
  machine?: string;
}

/** The chip naming where a row's guidance comes from, plus Off when its text is empty. */
function provenance(row: TicketGuidanceRow, machine?: string) {
  const source =
    row.source === 'builtin'
      ? settingScopeBadge('builtin', 'Built-in', 'Hot Sheet built-in guidance')
      : settingScopeBadge(row.source, settingScopeLabel(row.source, machine), settingScopeWhere(row.source, machine));
  return (
    <Row gap="xs" vAlign="middle" wrap rootAttributes={{ 'data-guidance-source': row.source }}>
      {source}
      {row.off && (
        <Badge
          tone="neutral"
          appearance="outline"
          size="compact"
          icon={<LucideIcon icon={CircleOff} name="circle-off" />}
          rootAttributes={{ 'data-guidance-off': '' }}
        >
          Off
        </Badge>
      )}
      {row.source !== 'builtin' && row.overrides && row.overrides !== 'builtin' && (
        <Text tone="quiet" size="compact" flush>
          {`Overrides ${settingScopeLabel(row.overrides, machine)}`}
        </Text>
      )}
    </Row>
  );
}

function menu(row: TicketGuidanceRow, machine?: string): PopupMenuEntry[] {
  const attributes = { 'data-guidance-type': row.kind, 'data-guidance-key': row.key },
    items: PopupMenuEntry[] = [
      {
        label: 'Edit Guidance…',
        icon: <LucideIcon icon={Pencil} name="pencil" />,
        action: TICKET_GUIDANCE_ACTIONS.editTicketGuidance.value,
        attributes,
      },
      {
        label: 'Turn Off for This Project',
        icon: <LucideIcon icon={CircleOff} name="circle-off" />,
        action: TICKET_GUIDANCE_ACTIONS.turnOffTicketGuidance.value,
        attributes,
        ...(row.off ? { disabled: true, disabledReason: 'This guidance is already off.' } : {}),
      },
    ];
  if (row.source !== 'builtin' && row.overrides)
    items.push({
      label: `Reset to ${ticketGuidanceResetLabel(row.overrides, machine)}`,
      icon: <LucideIcon icon={RotateCcw} name="rotate-ccw" />,
      action: TICKET_GUIDANCE_ACTIONS.resetTicketGuidance.value,
      attributes,
    });
  if (row.kind === 'tag' && !row.overrides)
    items.push(
      { kind: 'divider' },
      {
        label: 'Delete…',
        icon: <LucideIcon icon={Trash2} name="trash-2" color={uiColor('danger-on-quiet')} />,
        tone: 'danger',
        action: TICKET_GUIDANCE_ACTIONS.deleteTicketGuidance.value,
        attributes,
      },
    );
  return items;
}

function GuidanceRows({
  rows,
  saving,
  machine,
}: {
  rows: readonly TicketGuidanceRow[];
  saving: boolean;
  machine: string | undefined;
}) {
  return (
    <List>
      {rows.map((row) => (
        <ListActionRow
          action={TICKET_GUIDANCE_ACTIONS.editTicketGuidance.value}
          itemId={`${row.kind}:${row.key}`}
          accessibleLabel={`Edit ${row.label} Guidance`}
          disabled={saving}
          multiline
          label={row.label}
          description={
            <List gap="xs">
              <Text size="compact" tone="quiet" flush>
                {row.off ? 'No guidance is added to these tickets.' : row.text}
              </Text>
              {provenance(row, machine)}
            </List>
          }
          rootAttributes={{
            'data-ticket-guidance-row': '',
            'data-guidance-type': row.kind,
            'data-guidance-key': row.key,
            'data-key': `${row.kind}:${row.key}`,
          }}
          trailingMenu={{
            label: `${row.label} Guidance Actions`,
            icon: <LucideIcon icon={Ellipsis} name="ellipsis" />,
            disabled: saving,
            items: menu(row, machine),
          }}
        />
      ))}
    </List>
  );
}

/**
 * Project Settings › Ticket guidance (HS2-6HNKGA, Design v1; its own Project Settings entry by the
 * maintainer's choice B): the guidance an AI tool receives for each of the project's categories and for each
 * configured tag, where each entry comes from, and Off when empty text turns it off. A row opens Edit
 * Guidance…; its "…" menu adds Turn Off for This Project, Reset to the wider supplier, and Delete… for a tag
 * with nothing wider. Add Tag Guidance… sits in the settings heading's action slot.
 */
export function TicketGuidanceSettings({ rows, error, failed, saving = false, machine }: TicketGuidanceSettingsProps) {
  return (
    <section
      class="ticket-guidance-settings"
      data-component="ticket-guidance-settings"
      aria-busy={saving ? 'true' : 'false'}
    >
      <List gap="l">
        {!!error && (
          <StateBanner
            tone="danger"
            title={failed === 'read' ? 'Ticket guidance could not be loaded' : 'Ticket guidance could not be saved'}
            detail={error}
            copyLayout="stacked"
            action={
              failed === 'read' ? (
                <Button size="compact" action={TICKET_GUIDANCE_ACTIONS.retryTicketGuidance.value}>
                  Retry
                </Button>
              ) : undefined
            }
          />
        )}
        {rows === undefined ? (
          error ? (
            <></>
          ) : (
            <EmptyState title="Loading Ticket Guidance…" busy />
          )
        ) : (
          <>
            <section aria-label="Category Guidance" data-ticket-guidance-section="category">
              <ListHeader label="Category Guidance" />
              <GuidanceRows rows={rows.categories} saving={saving} machine={machine} />
            </section>
            <section aria-label="Tag Guidance" data-ticket-guidance-section="tag">
              <ListHeader label="Tag Guidance" />
              {rows.tags.length === 0 ? (
                <ListInsetText sides="rl">
                  <Text tone="quiet" size="compact" flush>
                    No tag has guidance yet. Use Add Tag Guidance… to add guidance for tickets with a tag.
                  </Text>
                </ListInsetText>
              ) : (
                <GuidanceRows rows={rows.tags} saving={saving} machine={machine} />
              )}
            </section>
          </>
        )}
      </List>
    </section>
  );
}
