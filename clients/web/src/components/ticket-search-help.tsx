import './ticket-search-field.css';
import '@kerfjs/ui/search-field.css';

import { Chip } from '@kerfjs/ui/chip';
import { flex, rem } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';

import { SEARCH_LIFECYCLE_ALIASES, SEARCH_LIFECYCLES } from '../inline-search';
import { TICKET_SEARCH_ACTIONS } from './ticket-search-field';

const localSearchDateExample = new Intl.DateTimeFormat(undefined, { dateStyle: 'short' }).format(new Date(2026, 8, 1));

const localSearchDateTimeExample = new Intl.DateTimeFormat(undefined, {
  dateStyle: 'short',
  timeStyle: 'short',
}).format(new Date(2026, 8, 1, 11, 5));

/** The syntax examples, grouped; each example renders as an insertable chip (HS2-65XJ6C, HS2-FR1Y70). */
const SEARCH_SYNTAX_GROUPS: readonly { label: string; examples: readonly string[] }[] = [
  { label: 'Tags', examples: ['tag:client', 'tag:"needs design"'] },
  { label: 'Groups', examples: ['group:onboarding', 'group:"board polish"', 'has:group'] },
  { label: 'Types', examples: ['type:bug', 'type:feature'] },
  // HS2-QZQQAD: a stored priority; `priority:urgent` also names `highest`.
  { label: 'Priorities', examples: ['priority:highest', 'priority:default', 'priority:low'] },
  { label: 'Milestones', examples: ['milestone:"1.0 Stable"', 'has:milestone', 'due:<=7d', 'is:overdue'] },
  { label: 'Git Branches', examples: ['branch:release/stable'] },
  // HS2-F3WJ5Z: an actor id or a role.
  { label: 'Creators', examples: ['created-by:human', 'created-by:ai', 'created-by:ux-review'] },
  { label: 'Content', examples: ['has:attachment', 'has:media-annotation', 'has:commit', 'attachment:*.png'] },
  {
    label: 'Workflow',
    // Derived from the shared `is:` list so help, chips, and matching cannot drift (HS2-2GCMY1).
    examples: SEARCH_LIFECYCLES.filter((value) => !SEARCH_LIFECYCLE_ALIASES.has(value)).map((value) => `is:${value}`),
  },
  {
    label: 'Dates',
    examples: [
      'updated-after:4h ago',
      `created-after:${localSearchDateExample}`,
      `completed-before:${localSearchDateTimeExample}`,
      'updated-after:2026-09-01T11:05',
    ],
  },
];

/**
 * One activatable syntax example: Kerf's action Chip (a native button, so Enter and Space work)
 * carrying the example as its item id; choosing it adds the example to the search (HS2-FR1Y70).
 */
function SyntaxChip({ example }: { example: string }) {
  return (
    <Chip
      action={TICKET_SEARCH_ACTIONS.insertSyntax.attrs['data-action']}
      actionLabel={`Add ${example} to the search`}
      itemId={example}
      size="compact"
      // Its label reads like the token chip it inserts, and truncates rather than overflowing a
      // phone-width popover; the action label keeps the whole example.
      truncate
    >
      {example}
    </Chip>
  );
}

/**
 * The syntax-help content. Kerf `openAnchoredSurface` hosts it (the non-modal `Search syntax`
 * dialog, its chrome, position, and top-layer or `wa-dialog` hosting) while the field's
 * `helpOpen` state is set (HS2-8TE69P).
 */
export function TicketSearchHelp({ id }: { id: string }) {
  return (
    <div
      class="ticket-search-surfaces ticket-search-field__help"
      data-ticket-search-for={id}
      data-search-field-keep-open
    >
      <List gap="xs">
        <List gap="2xs">
          <strong>Search syntax</strong>
          <Text tone="quiet" size="compact" flush>
            Type words, then add any filters you need.
          </Text>
        </List>
        {/* Each group is a label column beside wrapping example chips; in a narrow popover the
            examples drop under the label instead of clipping. */}
        <List gap="xs">
          {SEARCH_SYNTAX_GROUPS.map((group) => (
            <Row gap="xs" vAlign="top" wrap>
              <Row flex={flex(0, 0, rem(4.5))}>
                <Text variant="span" tone="quiet" size="compact" data-syntax-group={group.label}>
                  <strong>{group.label}</strong>
                </Text>
              </Row>
              <Row gap="2xs" wrap flex={flex(1, 1, rem(12.5))}>
                {group.examples.map((example) => (
                  <SyntaxChip example={example} />
                ))}
              </Row>
            </Row>
          ))}
        </List>
        <List gap="2xs" dividerSides="t">
          <Text tone="quiet" size="compact" flush>
            <strong>Combine filters</strong> with case-insensitive <code>AND</code>, <code>OR</code>, <code>NOT</code>,
            and parentheses.
          </Text>
          <Row>
            <SyntaxChip example="(client OR server) AND NOT is:archived" />
          </Row>
          <Text tone="quiet" size="compact" flush>
            NOT binds before AND, and AND before OR.
          </Text>
          <Text tone="quiet" size="compact" flush>
            <strong>Date fields:</strong> created, completed, started, verified, archived, and updated. Add{' '}
            <code>-before</code> or <code>-after</code>; local, relative, and ISO 8601 dates work.
          </Text>
        </List>
      </List>
    </div>
  );
}
