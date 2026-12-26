export type SearchDateField = 'created' | 'completed' | 'started' | 'verified' | 'archived' | 'updated';
export type SearchDateDirection = 'before' | 'after';
export type SearchPresence = 'attachment' | 'media-annotation' | 'commit' | 'group' | 'milestone';
/**
 * Every supported `is:` search value, the one source the chip tokenizer, the Boolean evaluator,
 * advanced-expression detection, and the syntax help derive from (HS2-2GCMY1). The server's
 * `saved_views.rs` `LIFECYCLES` must list the same values; a parity test pins it.
 */
export const SEARCH_LIFECYCLES = [
  'ai-created',
  'up-next',
  'active',
  'needs-review',
  'waiting-on-you',
  'blocked',
  'open',
  'closed',
  'duplicate',
  'not-started',
  'started',
  'completed',
  'verified',
  'backlog',
  'backlogged',
  'archived',
] as const;
export const WAITING_ON_YOU_SEARCH = 'is:waiting-on-you';
/**
 * HS2-VGPV7R: the `is:` values the server's index filters itself (`is=`), matching
 * `lifecycle.rs` `TicketLifecycle::ALL`; `active` compares leases with the read time
 * (HS2-M9F08J). `waiting-on-you` proves Git-source membership, so it stays client-evaluated.
 */
export const STORE_SEARCH_LIFECYCLES: readonly SearchLifecycle[] = SEARCH_LIFECYCLES.filter(
  (value) => value !== 'waiting-on-you',
);
export type SearchLifecycle = (typeof SEARCH_LIFECYCLES)[number];
/** Alternate spellings the syntax help does not list separately (`backlogged` is `backlog`). */
export const SEARCH_LIFECYCLE_ALIASES: ReadonlySet<SearchLifecycle> = new Set(['backlogged']);
/** The `is:` values as a regular-expression alternation (none contain metacharacters). */
export const SEARCH_LIFECYCLE_PATTERN = SEARCH_LIFECYCLES.join('|');

type InlineSearchTokenValue =
  | { kind: 'tag'; value: string; raw: string; label: string }
  /** `group:name` (HS2-44W3TP): the ticket's group, compared like the server's group key. */
  | { kind: 'group'; value: string; raw: string; label: string }
  /** `type:bug` (alias `category:`, HS2-Q5RDD1): the ticket's category id. */
  | { kind: 'type'; value: string; raw: string; label: string }
  /** `milestone:<id or "title">` (HS2-SV5CM3): a milestone id, or a named milestone's title. */
  | { kind: 'milestone'; value: string; raw: string; label: string }
  | { kind: 'branch'; value: string; raw: string; label: string }
  /** `created-by:<actor id or role>` (HS2-F3WJ5Z): who created the ticket. */
  | { kind: 'created-by'; value: string; raw: string; label: string }
  /** `priority:default` (HS2-QZQQAD): the ticket's stored (wire) priority; `urgent` names `highest`. */
  | { kind: 'priority'; value: SearchPriority; raw: string; label: string }
  /** `due:<=2026-12-01`, `due:>7d` (HS2-SV5CM3): a bound on the effective due date; `value` is the bound. */
  | { kind: 'due'; value: string; bound: SearchDueBound; raw: string; label: string }
  /** `is:overdue` (HS2-SV5CM3): open work whose effective due date has passed in the project zone. */
  | { kind: 'overdue'; value: 'overdue'; raw: string; label: string }
  | { kind: 'has'; value: SearchPresence; raw: string; label: string }
  | { kind: 'attachment'; value: string; raw: string; label: string }
  | { kind: 'is'; value: SearchLifecycle; raw: string; label: string }
  | { kind: 'date'; value: string; field: SearchDateField; direction: SearchDateDirection; raw: string; label: string };
export type InlineSearchToken = InlineSearchTokenValue & { offset?: number };
/** A `due:` comparison, as `saved_views.rs` `due_term` reads it (HS2-A820C1). */
export type SearchDueOp = '<' | '<=' | '>' | '>=';
/** A `due:` bound: a calendar date, or a number of days from now compared by deadline instant. */
export type SearchDueBound = { op: SearchDueOp; date: string } | { op: SearchDueOp; days: number };
export type InlineSearchPart = { kind: 'text'; value: string } | { kind: 'token'; token: InlineSearchToken };

/** Kerf `SearchFieldToken` shape (kept structural to avoid a runtime import in the model). */
export interface TokenSearchTokenLike {
  value: string;
  label: string;
  offset?: number;
  accessibleLabel?: string;
}

/**
 * Adapt an app `InlineSearchToken` to kerf's flat `SearchFieldToken`. Kerf keys chips on
 * `value`, so we key on the token's canonical `raw` for the controlled search model.
 */
export function toTokenSearchToken(token: InlineSearchToken): TokenSearchTokenLike {
  return {
    value: token.raw,
    label: token.label,
    offset: token.offset,
    accessibleLabel: token.label
      .replace(/^(tag|group|type|milestone|branch|priority):/, '$1 ')
      .replace(/^created-by:/, 'created by '),
  };
}

/** Compare the editor-owned search state without object-identity sensitivity. */
export function sameInlineSearchState(
  leftText: string,
  leftTokens: readonly InlineSearchToken[],
  rightText: string,
  rightTokens: readonly InlineSearchToken[],
): boolean {
  if (leftText !== rightText || leftTokens.length !== rightTokens.length) return false;
  return leftTokens.every((token, index) => {
    const right = rightTokens[index];
    return (
      right !== undefined &&
      token.raw === right.raw &&
      (token.offset ?? leftText.length) === (right.offset ?? rightText.length)
    );
  });
}

const dateFields: readonly SearchDateField[] = ['created', 'completed', 'started', 'verified', 'archived', 'updated'];
const unquote = (value: string) =>
  value.startsWith('"') && value.endsWith('"') ? value.slice(1, -1).replaceAll('\\"', '"') : value;
const quoteIfNeeded = (value: string) => (/\s/.test(value) ? `"${value.replaceAll('"', '\\"')}"` : value);

function localizedDigits(locale?: string) {
  const digits = new Map<string, string>();
  for (let value = 0; value < 10; value++)
    digits.set(new Intl.NumberFormat(locale, { useGrouping: false }).format(value), String(value));
  return digits;
}
function latinNumber(value: string, locale?: string) {
  const digits = localizedDigits(locale);
  return Number(Array.from(value, (character) => digits.get(character) ?? character).join(''));
}
function localDateOrder(locale?: string) {
  return new Intl.DateTimeFormat(locale, { year: 'numeric', month: 'numeric', day: 'numeric' })
    .formatToParts(new Date(2006, 10, 22))
    .filter((part) => part.type === 'year' || part.type === 'month' || part.type === 'day')
    .map((part) => part.type as 'year' | 'month' | 'day');
}
function localDayPeriods(locale?: string) {
  const value = (hour: number) =>
    new Intl.DateTimeFormat(locale, { hour: 'numeric', hour12: true })
      .formatToParts(new Date(2000, 0, 1, hour))
      .find((part) => part.type === 'dayPeriod')
      ?.value.toLocaleLowerCase(locale);
  return { am: value(1), pm: value(13) };
}

function validLocalDate(year: number, month: number, day: number, hour: number, minute: number) {
  if (month < 1 || month > 12 || day < 1 || day > 31 || hour < 0 || hour > 23 || minute < 0 || minute > 59)
    return undefined;
  const date = new Date(year, month - 1, day, hour, minute);
  return date.getFullYear() === year && date.getMonth() === month - 1 && date.getDate() === day ? date : undefined;
}

export function parseSearchDate(value: string, locale?: string, now = new Date()): string | undefined {
  const source = value.trim(),
    iso = source.match(/^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2})(?::\d{2}(?:\.\d+)?)?(Z|[+-]\d{2}:?\d{2})?)?$/i);
  if (iso) {
    if (iso[6]) {
      if (
        !validLocalDate(Number(iso[1]), Number(iso[2]), Number(iso[3]), 12, 0) ||
        Number(iso[4]) > 23 ||
        Number(iso[5]) > 59
      )
        return undefined;
      const timestamp = Date.parse(source);
      return Number.isNaN(timestamp) ? undefined : new Date(timestamp).toISOString();
    }
    return validLocalDate(
      Number(iso[1]),
      Number(iso[2]),
      Number(iso[3]),
      Number(iso[4] || 0),
      Number(iso[5] || 0),
    )?.toISOString();
  }
  const slashYmd = source.match(/^(\d{4})\/(\d{1,2})\/(\d{1,2})(?:\s+(\d{1,2}):(\d{2}))?$/);
  if (slashYmd)
    return validLocalDate(
      Number(slashYmd[1]),
      Number(slashYmd[2]),
      Number(slashYmd[3]),
      Number(slashYmd[4] || 0),
      Number(slashYmd[5] || 0),
    )?.toISOString();
  const relative = source.match(/^(\d+(?:\.\d+)?)\s*(m|h|d|w)\s+ago$/i);
  if (relative) {
    const units: { [key: string]: number } = { m: 60_000, h: 3_600_000, d: 86_400_000, w: 604_800_000 };
    const unit = units[(relative[2] ?? '').toLowerCase()];
    if (unit === undefined) return undefined;
    return new Date(now.getTime() - Number(relative[1]) * unit).toISOString();
  }
  const numbers = [...source.matchAll(/\p{Number}+/gu)];
  if (numbers.length < 3 || numbers.length > 5) return undefined;
  const order = localDateOrder(locale),
    parts = Object.fromEntries(
      order.map((key, index) => [key, latinNumber(numbers[index]?.[0] ?? '', locale)]),
    ) as Record<'year' | 'month' | 'day', number>;
  let hour = numbers[3] ? latinNumber(numbers[3][0], locale) : 0;
  const minute = numbers[4] ? latinNumber(numbers[4][0], locale) : 0;
  const timeSuffix = numbers[3] ? source.slice(numbers[3].index + numbers[3][0].length).toLocaleLowerCase(locale) : '',
    periods = localDayPeriods(locale),
    hasAm = Boolean(periods.am && timeSuffix.includes(periods.am)),
    hasPm = Boolean(periods.pm && timeSuffix.includes(periods.pm));
  if (hasAm || hasPm) {
    if (hour < 1 || hour > 12) return undefined;
    hour %= 12;
    if (hasPm) hour += 12;
  }
  const date = validLocalDate(parts.year, parts.month, parts.day, hour, minute);
  if (!date) return undefined;
  return date.toISOString();
}

/** The local calendar date (and optional minute) the date helper writes: `YYYY-MM-DD[THH:MM]`. */
const LOCAL_ISO_DATE = /^(\d{4})-(\d{2})-(\d{2})(?:T(\d{2}):(\d{2}))?$/;

/**
 * The chip label of a lifecycle date filter. A local `YYYY-MM-DD[THH:MM]` value — the editable
 * syntax the date helper writes — reads in the locale's short date (and time) format; every other
 * accepted form (relative `4h ago`, zoned ISO, locale-typed dates) keeps the text the person wrote.
 * Every chip path (date helper, typed filter, restored query, Kerf model rule) labels through this,
 * so one raw filter always shows one label (HS2-074E0P).
 */
export function searchDateLabel(
  field: SearchDateField,
  direction: SearchDateDirection,
  input: string,
  locale?: string,
): string {
  const iso = input.trim().match(LOCAL_ISO_DATE);
  if (!iso) return `${field} ${direction} ${input}`;
  // An absent optional time group is undefined at runtime, which `||` reads as midnight.
  const [hour, minute] = [iso[4] || '0', iso[5] || '0'],
    date = validLocalDate(Number(iso[1]), Number(iso[2]), Number(iso[3]), Number(hour), Number(minute));
  if (!date) return `${field} ${direction} ${input}`;
  const formatter = new Intl.DateTimeFormat(
    locale,
    iso[4] ? { dateStyle: 'short', timeStyle: 'short' } : { dateStyle: 'short' },
  );
  return `${field} ${direction} ${formatter.format(date)}`;
}

export function dateTokenFromInput(
  prefix: `${SearchDateField}-${SearchDateDirection}`,
  dateValue: string,
  timeValue = '',
  locale?: string,
): InlineSearchToken | undefined {
  const [year = NaN, month = NaN, day = NaN] = dateValue.split('-').map(Number),
    [hour = 0, minute = 0] = timeValue.split(':').map(Number),
    date = validLocalDate(year, month, day, hour, minute);
  if (!date) return undefined;
  const [field, direction] = prefix.split('-') as [SearchDateField, SearchDateDirection],
    input = `${dateValue}${timeValue ? `T${timeValue}` : ''}`;
  return {
    kind: 'date',
    field,
    direction,
    value: date.toISOString(),
    raw: `${prefix}:${input}`,
    label: searchDateLabel(field, direction, input, locale),
  };
}

/**
 * A category id as stored on tickets (HS2-Q5RDD1): lower case, with spaces and hyphens as
 * underscores, so `type:requirement-change` and `type:"Requirement change"` name `requirement_change`.
 */
export function ticketTypeKey(value: string): string {
  return value
    .trim()
    .toLowerCase()
    .replace(/[\s-]+/gu, '_');
}

const DUE_COMPARISON = /^(<=|>=|<|>)\s*(\S+)$/;

/** A `due:` bound (HS2-SV5CM3): `<`, `<=`, `>` or `>=`, then a real `YYYY-MM-DD` date or `Nd`. */
export function parseDueBound(input: string): SearchDueBound | undefined {
  const comparison = DUE_COMPARISON.exec(input.trim());
  if (!comparison) return undefined;
  const op = comparison[1] as SearchDueOp,
    bound = comparison[2] ?? '',
    days = /^(\d+)d$/i.exec(bound);
  if (days) return { op, days: Number(days[1]) };
  const parts = /^(\d{4})-(\d{2})-(\d{2})$/.exec(bound);
  if (!parts) return undefined;
  const [year, month, day] = [Number(parts[1]), Number(parts[2]), Number(parts[3])],
    date = new Date(Date.UTC(year, month - 1, day));
  if (date.getUTCFullYear() !== year || date.getUTCMonth() !== month - 1 || date.getUTCDate() !== day) return undefined;
  return { op, date: parts[0] };
}

/** The canonical text of a `due:` bound, the chip's value. */
export function dueBoundText(bound: SearchDueBound): string {
  return 'days' in bound ? `${bound.op}${bound.days}d` : `${bound.op}${bound.date}`;
}

/**
 * The inclusive `due_before` date the index filters for a bound, when it can: `<=date` as is and
 * `<date` as the day before. Day-count and lower bounds need the local evaluator.
 */
export function storeDueBefore(bound: SearchDueBound): string | undefined {
  if ('days' in bound) return undefined;
  if (bound.op === '<=') return bound.date;
  if (bound.op !== '<') return undefined;
  const date = new Date(`${bound.date}T00:00:00Z`);
  date.setUTCDate(date.getUTCDate() - 1);
  return date.toISOString().slice(0, 10);
}

/** The stored priorities a `priority:` term names, highest first (HS2-QZQQAD). */
export const SEARCH_PRIORITIES = ['highest', 'high', 'default', 'low', 'lowest'] as const;
export type SearchPriority = (typeof SEARCH_PRIORITIES)[number];

/**
 * The stored priority a `priority:` value names (HS2-QZQQAD), ASCII case-insensitively, or
 * `undefined` for any other value, which stays plain text. `urgent`, the client's label for
 * `highest`, names `highest`. Mirrors `saved_views::search_priority` in Rust.
 */
export function searchPriority(value: string): SearchPriority | undefined {
  const key = value.trim().replace(/[A-Z]/g, (letter) => letter.toLowerCase());
  if (key === 'urgent') return 'highest';
  return SEARCH_PRIORITIES.find((priority) => priority === key);
}

export function tokenFromRaw(raw: string): InlineSearchToken | undefined {
  const source = raw.trim();
  // HS2-SV5CM3: `is:overdue` reads due dates, not the lifecycle, so it is its own kind and the
  // `is:` list keeps its parity with `lifecycle.rs`.
  if (/^is:overdue$/i.test(source))
    return { kind: 'overdue', value: 'overdue', raw: 'is:overdue', label: 'is:overdue' };
  const due = source.match(/^due:(.+)$/i);
  if (due) {
    const bound = parseDueBound(unquote((due[1] ?? '').trim()));
    if (!bound) return undefined;
    const value = dueBoundText(bound);
    return { kind: 'due', value, bound, raw: `due:${value}`, label: `due:${value}` };
  }
  const lifecycle = source.match(new RegExp(`^is:(${SEARCH_LIFECYCLE_PATTERN})$`, 'i'));
  if (lifecycle) {
    const value = (lifecycle[1] ?? '').toLowerCase() as SearchLifecycle;
    return { kind: 'is', value, raw: `is:${value}`, label: `is:${value}` };
  }
  const presence = source.match(/^has:(attachment|media-annotation|commit|group|milestone)$/i);
  if (presence) {
    const value = (presence[1] ?? '').toLowerCase() as SearchPresence;
    return { kind: 'has', value, raw: `has:${value}`, label: `has ${value.replace('-', ' ')}` };
  }
  const tag = source.match(/^tag:("(?:\\.|[^"])*"|[^"\s]\S*)$/i);
  if (tag) {
    const value = unquote(tag[1] ?? '');
    return value ? { kind: 'tag', value, raw: `tag:${quoteIfNeeded(value)}`, label: `tag:${value}` } : undefined;
  }
  const group = source.match(/^group:("(?:\\.|[^"])*"|[^"\s]\S*)$/i);
  if (group) {
    const value = unquote(group[1] ?? '')
      .trim()
      .replace(/\s+/gu, ' ');
    return value ? { kind: 'group', value, raw: `group:${quoteIfNeeded(value)}`, label: `group:${value}` } : undefined;
  }
  // HS2-Q5RDD1: `type:` names a category id; `category:` is the same filter.
  const type = source.match(/^(?:type|category):("(?:\\.|[^"])*"|[^"\s]\S*)$/i);
  if (type) {
    const value = ticketTypeKey(unquote(type[1] ?? ''));
    return value ? { kind: 'type', value, raw: `type:${value}`, label: `type:${value}` } : undefined;
  }
  // HS2-QZQQAD: a known priority becomes a chip named by its stored value, as `type:` names a
  // category id; any other value stays plain text.
  const priority = source.match(/^priority:("(?:\\.|[^"])*"|[^"\s]\S*)$/i);
  const priorityValue = priority ? searchPriority(unquote(priority[1] ?? '')) : undefined;
  if (priorityValue)
    return {
      kind: 'priority',
      value: priorityValue,
      raw: `priority:${priorityValue}`,
      label: `priority:${priorityValue}`,
    };
  const milestone = source.match(/^milestone:("(?:\\.|[^"])*"|[^"\s]\S*)$/i);
  if (milestone) {
    const value = unquote(milestone[1] ?? '').trim();
    return value
      ? { kind: 'milestone', value, raw: `milestone:${quoteIfNeeded(value)}`, label: `milestone:${value}` }
      : undefined;
  }
  const branch = source.match(/^branch:("(?:\\.|[^"])*"|[^"\s]\S*)$/i);
  if (branch) {
    const value = unquote(branch[1] ?? '').trim();
    return value ? { kind: 'branch', value, raw: `branch:${branch[1] ?? ''}`, label: `branch:${value}` } : undefined;
  }
  // HS2-F3WJ5Z: before the date terms, which share the `created-` prefix.
  const creator = source.match(/^created-by:("(?:\\.|[^"])*"|[^"\s]\S*)$/i);
  if (creator) {
    const value = unquote(creator[1] ?? '').trim();
    return value
      ? { kind: 'created-by', value, raw: `created-by:${quoteIfNeeded(value)}`, label: `created-by:${value}` }
      : undefined;
  }
  const attachment = source.match(/^attachment:("(?:\\.|[^"])*"|[^"\s]\S*)$/i);
  if (attachment) {
    const value = unquote(attachment[1] ?? '');
    return value
      ? { kind: 'attachment', value, raw: `attachment:${quoteIfNeeded(value)}`, label: `attachment:${value}` }
      : undefined;
  }
  const date = source.match(new RegExp(`^(${dateFields.join('|')})-(before|after):(.+)$`, 'i'));
  if (date) {
    // A relative value may arrive quoted (`updated-after:"4h ago"`), the canonical chip form (HS2-5JXBQY).
    const input = unquote((date[3] ?? '').trim()),
      value = parseSearchDate(input);
    if (!value) return undefined;
    const field = (date[1] ?? '').toLowerCase() as SearchDateField,
      direction = (date[2] ?? '').toLowerCase() as SearchDateDirection;
    return {
      kind: 'date',
      field,
      direction,
      value,
      raw: `${field}-${direction}:${(date[3] ?? '').trim()}`,
      label: searchDateLabel(field, direction, input),
    };
  }
  return undefined;
}

/** Consume one complete special token at the end of the input, leaving ordinary text intact. */
export function consumeSearchToken(input: string, force = false): { text: string; token?: InlineSearchToken } {
  const complete = force || /\s$/.test(input);
  const trimmed = input.trimEnd();
  const starts = [
    ...trimmed.matchAll(
      /(?:^|\s)(is:|tag:|group:|type:|category:|priority:|milestone:|branch:|created-by:|due:|has:|attachment:|(?:created|completed|started|verified|archived|updated)-(?:before|after):)/gi,
    ),
  ];
  const start = starts.at(-1)?.index;
  if (start === undefined) return { text: input };
  const raw = trimmed.slice(start).trimStart();
  const quotedComplete = !raw.includes('"') || /(?<!\\)"$/.test(raw);
  const token = quotedComplete && complete ? tokenFromRaw(raw) : undefined;
  return token ? { text: trimmed.slice(0, start).trimEnd(), token } : { text: input };
}

/** Consume every complete structured token, including tokens embedded in boolean text. */
export function consumeSearchTokens(
  input: string,
  force = false,
): { text: string; tokens: InlineSearchToken[]; removed: ReadonlyArray<{ start: number; end: number }> } {
  const pattern =
      /(?:^|[\s(])((?:is|tag|group|type|category|priority|milestone|branch|created-by|due|has|attachment):(?:"(?:\\.|[^"])*"|[^"\s()][^\s()]*)|(?:created|completed|started|verified|archived|updated)-(?:before|after):(?:"(?:\\.|[^"])*"|[^"\s()][^\s()]*(?:\s+ago)?))(?=$|[\s)])/gi,
    result: InlineSearchToken[] = [],
    removed: Array<{ start: number; end: number }> = [];
  let text = '',
    cursor = 0;
  for (const match of input.matchAll(pattern)) {
    const raw = match[1];
    if (raw === undefined) continue;
    const start = match.index + match[0].lastIndexOf(raw),
      end = start + raw.length;
    if (end === input.length && !force && !/\s$/.test(input)) continue;
    const token = tokenFromRaw(raw);
    if (!token) continue;
    text += input.slice(cursor, start);
    result.push({ ...token, offset: text.length });
    removed.push({ start, end });
    cursor = end;
  }
  const suffix = input.slice(cursor);
  text += result.length && /^\s+$/.test(suffix) ? '' : suffix;
  return { text, tokens: result, removed };
}

export type SearchDatePrefix = `${SearchDateField}-${SearchDateDirection}`;

export function activeDatePrefix(input: string): SearchDatePrefix | undefined {
  const match = input.match(/(?:^|\s)((?:created|completed|started|verified|archived|updated)-(?:before|after)):.*$/i);
  if (!match) return undefined;
  return match[1]?.toLowerCase() as SearchDatePrefix | undefined;
}

/** Split the editable text around the committed, atomic tokens that live inside it. */
export function inlineSearchParts(input: string, tokens: readonly InlineSearchToken[]): InlineSearchPart[] {
  const ordered = tokens
      .map((token, index) => ({
        token,
        index,
        offset: Math.max(0, Math.min(input.length, token.offset ?? input.length)),
      }))
      .sort((left, right) => left.offset - right.offset || left.index - right.index),
    parts: InlineSearchPart[] = [];
  let cursor = 0;
  for (const { token, offset } of ordered) {
    parts.push({ kind: 'text', value: input.slice(cursor, offset) });
    parts.push({ kind: 'token', token: { ...token, offset } });
    cursor = offset;
  }
  parts.push({ kind: 'text', value: input.slice(cursor) });
  return parts;
}

/** Rebuild the readable expression while retaining the visual order of committed tokens. */
export function orderedSearchText(
  input: string,
  tokens: readonly InlineSearchToken[],
  include: (token: InlineSearchToken) => boolean = (token) => token.kind === 'is' || token.kind === 'tag',
) {
  const parts = inlineSearchParts(input, tokens).filter((part) => part.kind === 'text' || include(part.token));
  let result = '';
  for (const [index, part] of parts.entries()) {
    const value = part.kind === 'text' ? part.value : part.token.raw;
    if (!value) continue;
    const previous = result.at(-1),
      next = parts.at(index + 1),
      nextValue = next?.kind === 'text' ? next.value : next?.token.raw;
    if (part.kind === 'token' && previous && !/[\s(]/.test(previous)) result += ' ';
    result += value;
    if (part.kind === 'token' && nextValue && !/^[\s)]/.test(nextValue)) result += ' ';
  }
  return result.trim();
}

/** Treat a complete token still in the editor as structured search without changing the UI. */
export function effectiveSearch(input: string, tokens: readonly InlineSearchToken[]) {
  const parsed = consumeSearchToken(input, true),
    text = parsed.token ? parsed.text : input,
    next =
      parsed.token && !tokens.some((token) => token.kind === parsed.token!.kind && token.value === parsed.token!.value)
        ? [...tokens, { ...parsed.token, offset: text.length }]
        : [...tokens];
  const ordered = orderedSearchText(text, next, () => true),
    advanced = /(?:^|[\s(])(?:AND|OR|NOT)(?=$|[\s)])|[()]/i.test(ordered);
  // `is:`, `due:` and `is:overdue` chips stay in the text: the store strips what its index
  // evaluates (`storeSearchText`) and the rest reaches the local evaluator (HS2-SV5CM3).
  const evaluated = (token: InlineSearchToken) =>
    token.kind === 'is' || token.kind === 'due' || token.kind === 'overdue' || token.kind === 'created-by';
  const branch =
    next.some((token) => token.kind === 'branch') ||
    (/branch:/i.test(text) && consumeSearchTokens(text, true).tokens.some((token) => token.kind === 'branch'));
  return { text: advanced || branch ? ordered : orderedSearchText(text, next, evaluated), tokens: next };
}

export function tokenQuery(tokens: readonly InlineSearchToken[]) {
  const query: Record<string, string | boolean> = {};
  const tags = tokens
    .filter((token): token is Extract<InlineSearchToken, { kind: 'tag' }> => token.kind === 'tag')
    .map((token) => token.value);
  if (tags.length) query.tags = tags.join(',');
  if (tokens.some((token) => token.kind === 'has' && token.value === 'attachment')) query.has_attachment = true;
  if (tokens.some((token) => token.kind === 'has' && token.value === 'media-annotation'))
    query.has_media_annotation = true;
  if (tokens.some((token) => token.kind === 'has' && token.value === 'commit')) query.has_commit = true;
  if (tokens.some((token) => token.kind === 'has' && token.value === 'group')) query.has_group = true;
  if (tokens.some((token) => token.kind === 'has' && token.value === 'milestone')) query.has_milestone = true;
  // HS2-SV5CM3: one milestone filter applies at a time, like `group:`; the last chip wins.
  const milestone = [...tokens]
    .reverse()
    .find((token): token is Extract<InlineSearchToken, { kind: 'milestone' }> => token.kind === 'milestone');
  if (milestone) query.milestone = milestone.value;
  // The index takes an inclusive date bound; the earliest of several applies.
  const dueBefore = tokens
    .flatMap((token) => (token.kind === 'due' ? [storeDueBefore(token.bound)] : []))
    .filter((date): date is string => date !== undefined)
    .sort()[0];
  if (dueBefore) query.due_before = dueBefore;
  const group = [...tokens]
    .reverse()
    .find((token): token is Extract<InlineSearchToken, { kind: 'group' }> => token.kind === 'group');
  if (group) query.group = group.value;
  // HS2-Q5RDD1: one category filter applies at a time, like `group:`; the last chip wins.
  const type = [...tokens]
    .reverse()
    .find((token): token is Extract<InlineSearchToken, { kind: 'type' }> => token.kind === 'type');
  if (type) query.category = type.value;
  // HS2-QZQQAD: the index takes one priority; the last chip is sent and every chip applies locally.
  const priority = [...tokens]
    .reverse()
    .find((token): token is Extract<InlineSearchToken, { kind: 'priority' }> => token.kind === 'priority');
  if (priority) query.priority = priority.value;
  const attachment = [...tokens]
    .reverse()
    .find((token): token is Extract<InlineSearchToken, { kind: 'attachment' }> => token.kind === 'attachment');
  if (attachment) query.attachment = attachment.value;
  // HS2-VGPV7R: every store-evaluable `is:` term is one index filter; all must hold.
  const states = [
    ...new Set(
      tokens
        .filter((token): token is Extract<InlineSearchToken, { kind: 'is' }> => token.kind === 'is')
        .map((token) => token.value.toLowerCase() as SearchLifecycle)
        .filter((value) => STORE_SEARCH_LIFECYCLES.includes(value)),
    ),
  ];
  if (states.length) query.is = states.join(',');
  for (const token of tokens) {
    if (token.kind !== 'date') continue;
    const field = token.field === 'started' || token.field === 'archived' ? 'updated' : token.field;
    query[`${field}_${token.direction}`] = token.value;
    if (token.field === 'started') query.status = 'started';
    if (token.field === 'archived') query.status = 'archive';
  }
  return query;
}
