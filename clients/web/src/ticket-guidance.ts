/**
 * Project Settings › Ticket guidance (HS2-6HNKGA, Design v1 with the maintainer's answers: its own Project
 * Settings entry, the project's categories only, an explicit Save). The core-owned `auto_context` setting is
 * an array of `{type, key, text}` entries in each scope; the server layers them one by one over its built-in
 * category guidance (Global, then Shared, then Local) and an entry with empty text turns that guidance off
 * (`crates/hotsheet-ticketing/src/auto_context.rs`). This pure model derives what each row shows and which
 * per-scope arrays an action writes, from one HS2-Y3D3SW provenance read.
 */
import type { SettingProvenance, SettingScope } from './api';
import { SETTING_SCOPE_ORDER, settingScopeLabel } from './setting-scopes';

/** The registered settings key (HS2-Y3D3SW registry), read and written at `/checkouts/{project}/settings/auto_context`. */
export const AUTO_CONTEXT_KEY = 'auto_context';
/** The most guidance text the dialog accepts. */
export const MAX_TICKET_GUIDANCE_TEXT = 4000;
/** The most characters a tag name may have in the Add Tag Guidance dialog. */
export const MAX_TICKET_GUIDANCE_TAG = 64;

export type TicketGuidanceKind = 'category' | 'tag';

export interface TicketGuidanceEntry {
  readonly type: TicketGuidanceKind;
  readonly key: string;
  readonly text: string;
}

/** A category the page lists, with its person-facing name. */
export interface TicketGuidanceCategory {
  readonly value: string;
  readonly label: string;
}

/** One row of the page. */
export interface TicketGuidanceRow {
  readonly kind: TicketGuidanceKind;
  readonly key: string;
  /** The category's name, or the tag as configured. */
  readonly label: string;
  /** The guidance an AI tool receives; empty when off. */
  readonly text: string;
  /** The entry's text is empty, so no guidance is added. */
  readonly off: boolean;
  /** The scope that supplies the entry, or the built-in guidance. */
  readonly source: SettingScope | 'builtin';
  /** The next wider supplier the source overrides: a layer, or the built-in guidance. */
  readonly overrides?: SettingScope | 'builtin';
  /** The built-in guidance for this category, if it has one. */
  readonly builtIn?: string;
}

/** One scope's new array; `undefined` removes the key from that scope. */
export interface TicketGuidanceWrite {
  readonly scope: SettingScope;
  readonly value: readonly TicketGuidanceEntry[] | undefined;
}

const isEntry = (value: unknown): value is TicketGuidanceEntry =>
  typeof value === 'object' &&
  value !== null &&
  ((value as TicketGuidanceEntry).type === 'category' || (value as TicketGuidanceEntry).type === 'tag') &&
  typeof (value as TicketGuidanceEntry).key === 'string' &&
  typeof (value as TicketGuidanceEntry).text === 'string';

/** One layer's (or the built-in) entries; anything that is not an entry list reads as none. */
export function ticketGuidanceEntries(value: unknown): TicketGuidanceEntry[] {
  return Array.isArray(value)
    ? value.filter(isEntry).map((entry) => ({ type: entry.type, key: entry.key, text: entry.text }))
    : [];
}

const same = (entry: TicketGuidanceEntry, kind: TicketGuidanceKind, key: string) =>
  entry.type === kind && entry.key === key;

function layer(provenance: SettingProvenance, scope: SettingScope): TicketGuidanceEntry[] {
  return ticketGuidanceEntries(provenance.layers[scope]);
}

function builtInText(provenance: SettingProvenance, kind: TicketGuidanceKind, key: string): string | undefined {
  return ticketGuidanceEntries(provenance.built_in).find((entry) => same(entry, kind, key))?.text;
}

/** Layers holding the entry, widest first. */
function holders(provenance: SettingProvenance, kind: TicketGuidanceKind, key: string): SettingScope[] {
  return SETTING_SCOPE_ORDER.filter((scope) => layer(provenance, scope).some((entry) => same(entry, kind, key)));
}

function row(
  provenance: SettingProvenance,
  kind: TicketGuidanceKind,
  key: string,
  label: string,
): TicketGuidanceRow | undefined {
  const builtIn = kind === 'category' ? builtInText(provenance, kind, key) : undefined,
    found = holders(provenance, kind, key),
    source = found.at(-1);
  if (!source) {
    if (builtIn === undefined) return undefined;
    return { kind, key, label, text: builtIn, off: !builtIn.trim(), source: 'builtin', builtIn };
  }
  const text = layer(provenance, source).find((entry) => same(entry, kind, key))?.text ?? '',
    wider = found.at(-2) ?? (builtIn === undefined ? undefined : 'builtin');
  return {
    kind,
    key,
    label,
    text,
    off: !text.trim(),
    source,
    ...(wider ? { overrides: wider } : {}),
    ...(builtIn === undefined ? {} : { builtIn }),
  };
}

const categoryName = (key: string) => {
  const words = key.replaceAll(/[_-]+/g, ' ').trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : key;
};

/**
 * The rows the page lists: the project's categories in their usual order, then any other category a layer
 * configures (so no configured guidance is hidden), then every configured tag in alphabetical order. The
 * built-in design categories (concept, revision, asset…) show only when a layer configures them (choice A).
 */
export function ticketGuidanceRows(
  provenance: SettingProvenance,
  categories: readonly TicketGuidanceCategory[],
): { categories: TicketGuidanceRow[]; tags: TicketGuidanceRow[] } {
  const configured = SETTING_SCOPE_ORDER.flatMap((scope) => layer(provenance, scope)),
    listed = new Set(categories.map((category) => category.value)),
    extraCategories = [
      ...new Set(
        configured.filter((entry) => entry.type === 'category' && !listed.has(entry.key)).map((entry) => entry.key),
      ),
    ].sort((a, b) => a.localeCompare(b)),
    tags = [...new Set(configured.filter((entry) => entry.type === 'tag').map((entry) => entry.key))].sort((a, b) =>
      a.localeCompare(b, undefined, { sensitivity: 'base' }),
    );
  return {
    categories: [
      ...categories.map((category) => row(provenance, 'category', category.value, category.label)),
      ...extraCategories.map((key) => row(provenance, 'category', key, categoryName(key))),
    ].filter((item): item is TicketGuidanceRow => item !== undefined),
    tags: tags
      .map((key) => row(provenance, 'tag', key, key))
      .filter((item): item is TicketGuidanceRow => item !== undefined),
  };
}

/** Find one row by its kind and key. */
export function findTicketGuidanceRow(
  provenance: SettingProvenance,
  categories: readonly TicketGuidanceCategory[],
  kind: TicketGuidanceKind,
  key: string,
): TicketGuidanceRow | undefined {
  const rows = ticketGuidanceRows(provenance, categories);
  return (kind === 'category' ? rows.categories : rows.tags).find((item) => item.key === key);
}

const rank = (scope: SettingScope) => SETTING_SCOPE_ORDER.indexOf(scope);

function upsert(entries: readonly TicketGuidanceEntry[], entry: TicketGuidanceEntry): TicketGuidanceEntry[] {
  return entries.some((item) => same(item, entry.type, entry.key))
    ? entries.map((item) => (same(item, entry.type, entry.key) ? entry : item))
    : [...entries, entry];
}

function without(provenance: SettingProvenance, scope: SettingScope, kind: TicketGuidanceKind, key: string) {
  const rest = layer(provenance, scope).filter((entry) => !same(entry, kind, key));
  return { scope, value: rest.length ? rest : undefined };
}

/**
 * Save guidance text to `target` (HS2-6HNKGA). The entry is written there. When the current source is a
 * narrower layer it is removed from it, so the saved text takes effect; a wider source is kept, because it
 * still serves other projects or teammates (the same rule as the scope chip's move, HS2-8D5S9E).
 */
export function planTicketGuidanceSave(
  provenance: SettingProvenance,
  kind: TicketGuidanceKind,
  key: string,
  text: string,
  target: SettingScope,
): TicketGuidanceWrite[] {
  if (!provenance.scopes.includes(target)) return [];
  const writes: TicketGuidanceWrite[] = [
    { scope: target, value: upsert(layer(provenance, target), { type: kind, key, text }) },
  ];
  const source = holders(provenance, kind, key).at(-1);
  if (source && rank(source) > rank(target)) writes.push(without(provenance, source, kind, key));
  return writes;
}

/** Reset or Delete: remove the entry from the layer that supplies it, so the next wider supplier applies. */
export function planTicketGuidanceRemove(
  provenance: SettingProvenance,
  kind: TicketGuidanceKind,
  key: string,
): TicketGuidanceWrite[] {
  const source = holders(provenance, kind, key).at(-1);
  return source && provenance.scopes.includes(source) ? [without(provenance, source, kind, key)] : [];
}

/**
 * The scope Turn Off for This Project writes (interim decision, HS2-6HNKGA): the row's own project scope
 * (Shared with project or Only on this machine), else Shared with project. It never writes the machine-wide
 * layer, which would turn the guidance off for every project.
 */
export function ticketGuidanceTurnOffScope(row: Pick<TicketGuidanceRow, 'source'>): SettingScope {
  return row.source === 'shared' || row.source === 'local' ? row.source : 'shared';
}

/** The scope the edit dialog's Save To starts at: the row's own layer, else the setting's default scope. */
export function ticketGuidanceDefaultScope(
  provenance: SettingProvenance,
  row?: Pick<TicketGuidanceRow, 'source'>,
): SettingScope {
  return row && row.source !== 'builtin' ? row.source : provenance.default_scope;
}

/** What Reset offers: the next wider supplier's name (`Built-in`, `Shared with project`…). */
export function ticketGuidanceResetLabel(overrides: SettingScope | 'builtin', machine?: string): string {
  return overrides === 'builtin' ? 'Built-in' : settingScopeLabel(overrides, machine);
}

/** Where an existing entry lives, as the duplicate-tag message says it. */
function scopePhrase(source: SettingScope | 'builtin', machine?: string): string {
  const name = machine?.trim() || 'this machine';
  switch (source) {
    case 'shared':
      return 'shared with the project';
    case 'local':
      return `only on ${name}`;
    case 'global':
      return `for all projects on ${name}`;
    case 'builtin':
      return 'built in';
    default:
      return source satisfies never;
  }
}

/**
 * Why the Add Tag Guidance dialog cannot add `tag` yet, or undefined. A tag that already has guidance is
 * matched case-insensitively, as the resolver matches ticket tags, and the message points at that entry.
 */
export function ticketGuidanceTagProblem(
  tags: readonly Pick<TicketGuidanceRow, 'key' | 'source'>[],
  tag: string,
  machine?: string,
): string | undefined {
  const name = tag.trim();
  if (!name) return undefined;
  const existing = tags.find((item) => item.key.toLowerCase() === name.toLowerCase());
  return existing
    ? `${existing.key} already has guidance, ${scopePhrase(existing.source, machine)}. Edit that entry instead.`
    : undefined;
}

/** Whether any write lands in the committed shared settings (the shared-write toast, HS2-BDW1BN). */
export function ticketGuidanceWritesShared(writes: readonly TicketGuidanceWrite[]): boolean {
  return writes.some((write) => write.scope === 'shared');
}
