import type { SearchFieldValue } from '@kerfjs/ui/search-field';
import {
  createSearchFieldModel,
  type SearchFieldModel,
  type SearchFieldRule,
  type SearchFieldState,
} from '@kerfjs/ui/search-field-model';

import { DEFAULT_TICKET_CATEGORIES } from './components/category-presentation';
import {
  consumeSearchTokens,
  type InlineSearchToken,
  parseSearchDate,
  SEARCH_PRIORITIES,
  type SearchDateDirection,
  type SearchDateField,
  searchDateLabel,
  ticketTypeKey,
  tokenFromRaw,
  toTokenSearchToken,
} from './inline-search';
import { existingTicketGroup, normalizeTicketGroupName, ticketGroupNameKey } from './ticket-groups';

/**
 * The ticket search grammar as Kerf `SearchFieldModel` rules (HS2-5JXBQY, evaluated in
 * HS2-HHRYP9 / HS2-06Q4MG): `tag`, `group`, `is`, `has`, and `attachment`, plus the twelve lifecycle date
 * filters as hyphenated rule names. Every rule parses through the app's own `tokenFromRaw`, so a
 * chip Kerf commits is exactly a chip the app parser would have produced, and the `tag` rule's
 * suggestions exclude tags already committed as chips.
 */
export const TICKET_SEARCH_DATE_FIELDS: readonly SearchDateField[] = [
  'created',
  'completed',
  'started',
  'verified',
  'archived',
  'updated',
];
const DATE_DIRECTIONS: readonly SearchDateDirection[] = ['before', 'after'];
/** The most suggestions a `tag:` prefix offers at once. */
export const TICKET_SEARCH_TAG_SUGGESTION_LIMIT = 8;

const defaultSearchTypes = () => DEFAULT_TICKET_CATEGORIES.map((category) => category.value);
const quoteTag = (tag: string) => (/\s/.test(tag) ? `"${tag}"` : tag);
const parseAs = (kind: InlineSearchToken['kind'], name: string) => (input: string) => {
  const token = tokenFromRaw(`${name}:${quoteTag(input)}`);
  return token?.kind === kind ? token.value : undefined;
};

export interface TicketSearchModelOptions {
  /** Every tag the project offers, canonical casing, read lazily when a `tag:` prefix is typed. */
  readonly tags: () => readonly string[];
  /** Every group the project's loaded tickets name, read lazily when a `group:` prefix is typed. */
  readonly groups?: () => readonly string[];
  /** Category ids a `type:` prefix completes; the built-in categories when omitted (HS2-Q5RDD1). */
  readonly types?: () => readonly string[];
  /** Milestone titles a `milestone:` prefix completes (HS2-SV5CM3); none when omitted. */
  readonly milestones?: () => readonly string[];
  readonly initial?: SearchFieldValue;
  /** Runs after Kerf's managed clear, for app state that belongs to the field (open help, errors). */
  readonly onClear?: () => void;
}

/** The grammar rules for one ticket search model. */
export function ticketSearchRules(
  tags: () => readonly string[],
  groups: () => readonly string[] = () => [],
  types: () => readonly string[] = defaultSearchTypes,
  milestones: () => readonly string[] = () => [],
): SearchFieldRule[] {
  return [
    {
      name: 'tag',
      parse: (input) => tags().find((tag) => tag.toLowerCase() === input.toLowerCase()) ?? input,
      label: (value) => `tag:${value}`,
      suggest: (input, state) => {
        // Kerf hands an unfinished quoted value through with its opening quote.
        const prefix = input.replace(/^"/, '').toLowerCase(),
          committed = new Set(
            state.tokens.filter((token) => token.kind === 'tag').map((token) => token.parsedValue.toLowerCase()),
          );
        return tags()
          .filter((tag) => !committed.has(tag.toLowerCase()) && tag.toLowerCase().startsWith(prefix))
          .slice(0, TICKET_SEARCH_TAG_SUGGESTION_LIMIT)
          .map((tag) => ({ value: tag, label: `tag:${quoteTag(tag)}` }));
      },
    },
    {
      // HS2-44W3TP: `group:` completes existing group display names (HS2-9KZSD4); one group filter applies at a time.
      name: 'group',
      parse: (input) => {
        const typed = normalizeTicketGroupName(input);
        return existingTicketGroup(typed, groups()) ?? (typed || undefined);
      },
      label: (value) => `group:${value}`,
      suggest: (input) => {
        const prefix = ticketGroupNameKey(input.replace(/^"/, ''));
        return groups()
          .filter((group) => ticketGroupNameKey(group).startsWith(prefix))
          .slice(0, TICKET_SEARCH_TAG_SUGGESTION_LIMIT)
          .map((group) => ({ value: group, label: `group:${quoteTag(group)}` }));
      },
    },
    // HS2-Q5RDD1: `type:` completes category ids; `category:` is the same filter.
    {
      name: 'type',
      parse: parseAs('type', 'type'),
      label: (value) => `type:${value}`,
      suggest: (input) => {
        const prefix = ticketTypeKey(input.replace(/^"/, ''));
        return types()
          .filter((type) => type.startsWith(prefix))
          .slice(0, TICKET_SEARCH_TAG_SUGGESTION_LIMIT)
          .map((type) => ({ value: type, label: `type:${type}` }));
      },
    },
    { name: 'category', parse: parseAs('type', 'category'), label: (value) => `type:${value}` },
    // HS2-SV5CM3: `milestone:` completes the checkout's milestone titles and also takes an id.
    {
      name: 'milestone',
      parse: parseAs('milestone', 'milestone'),
      label: (value) => `milestone:${value}`,
      suggest: (input) => {
        const prefix = input.replace(/^"/, '').trim().toLowerCase();
        return milestones()
          .filter((title) => title.toLowerCase().startsWith(prefix))
          .slice(0, TICKET_SEARCH_TAG_SUGGESTION_LIMIT)
          .map((title) => ({ value: title, label: `milestone:${quoteTag(title)}` }));
      },
    },
    // HS2-QZQQAD: `priority:` completes the stored priorities, highest first.
    {
      name: 'priority',
      parse: parseAs('priority', 'priority'),
      label: (value) => `priority:${value}`,
      suggest: (input) => {
        const prefix = input.replace(/^"/, '').trim().toLowerCase();
        return SEARCH_PRIORITIES.filter((priority) => priority.startsWith(prefix)).map((priority) => ({
          value: priority,
          label: `priority:${priority}`,
        }));
      },
    },
    { name: 'branch', parse: parseAs('branch', 'branch') },
    // HS2-F3WJ5Z: who created the ticket, by actor id or role.
    { name: 'created-by', parse: parseAs('created-by', 'created-by'), label: (value) => `created-by:${value}` },
    { name: 'due', parse: parseAs('due', 'due'), label: (value) => `due:${value}` },
    // `is:overdue` is its own token kind (HS2-SV5CM3) but shares the `is:` prefix.
    {
      name: 'is',
      parse: (input) => {
        const token = tokenFromRaw(`is:${input}`);
        return token?.kind === 'is' || token?.kind === 'overdue' ? token.value : undefined;
      },
    },
    {
      name: 'has',
      parse: parseAs('has', 'has'),
      label: (value) => `has ${value.replace('-', ' ')}`,
    },
    { name: 'attachment', parse: parseAs('attachment', 'attachment') },
    ...TICKET_SEARCH_DATE_FIELDS.flatMap((field) =>
      DATE_DIRECTIONS.map((direction): SearchFieldRule => ({
        name: `${field}-${direction}`,
        parse: (input) => parseSearchDate(input),
        label: (_value, input) => searchDateLabel(field, direction, input),
      })),
    ),
  ];
}

/**
 * A Kerf-managed ticket search model: parsing, chips, suggestions, edit/remove/clear/commit/replace
 * all belong to Kerf; the app projects `state` into its own signals and reacts to clears.
 */
export function createTicketSearchModel({
  tags,
  groups,
  types,
  milestones,
  initial,
  onClear,
}: TicketSearchModelOptions): SearchFieldModel {
  const model = createSearchFieldModel({ rules: ticketSearchRules(tags, groups, types, milestones), initial });
  const normalized = (value: SearchFieldValue): SearchFieldValue => ({
    ...value,
    query: quoteRelativeDates(value.query),
  });
  return {
    ...model,
    edit(value, commit) {
      model.edit(normalized(value), commit);
    },
    submit(value) {
      model.submit(normalized(value));
    },
    replace(value) {
      model.replace(normalized(value));
    },
    clear() {
      model.clear();
      onClear?.();
    },
  };
}

const RELATIVE_DATE_FILTER =
  /((?:created|completed|started|verified|archived|updated)-(?:before|after):)(\d+(?:\.\d+)?\s*[mhdw])\s+ago(?=$|[\s)])/gi;

/**
 * Kerf's grammar takes an unquoted value up to the next whitespace, so the documented relative
 * syntax `updated-after:4h ago` is quoted (`updated-after:"4h ago"`) before Kerf parses it; the
 * quoted form is the chip's canonical value and the app parser reads both.
 */
export function quoteRelativeDates(query: string): string {
  return query.replace(RELATIVE_DATE_FILTER, (_match, prefix: string, amount: string) => `${prefix}"${amount} ago"`);
}

/** The model's committed chips as the app's structured tokens (parsed values, raw, label, offset). */
export function inlineSearchTokens(state: SearchFieldState): InlineSearchToken[] {
  return state.tokens.flatMap((token) => {
    const parsed = tokenFromRaw(token.value);
    return parsed ? [{ ...parsed, offset: token.offset }] : [];
  });
}

/**
 * Replace a model's query from plain text (a restored session, a seeded saved-view query): complete
 * filters in the text become chips, through the app parser so a trailing filter commits too.
 */
export function replaceTicketSearch(model: SearchFieldModel, text: string): void {
  const parsed = consumeSearchTokens(text, true);
  model.replace({ query: parsed.text, tokens: parsed.tokens.map(toTokenSearchToken) });
}
