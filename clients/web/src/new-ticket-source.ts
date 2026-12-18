import { type Capabilities, type ProviderDescriptor } from './api';

/** One ticket source a project can address, projected from its provider descriptor (HS2-NZMJBJ). */
export interface TicketSourceChoice {
  connectionId: string;
  name: string;
  /** Provider kind (`git`, `github`, …) and its locator, for the Ticket sources panel (HS2-3SCH1K). */
  provider: string;
  locator: string;
  capabilities: Capabilities;
  default: boolean;
  color?: string;
  unverifiedRecovery?: boolean;
  identityReviewRequired?: boolean;
  identityMismatch?: boolean;
  storeUnavailable?: boolean;
  /** A Git source's prefix for new ticket slugs (HS2-8QJ6W3). */
  ticketPrefix?: string;
}

/**
 * A project's ticket sources: the default source's name and capabilities (what most surfaces
 * consult) plus every source the project can address, so the new-ticket composer can offer a
 * target choice when more than one can create tickets.
 */
export interface ProjectTicketSources {
  name: string;
  capabilities: Capabilities;
  connectionId?: string;
  sources: readonly TicketSourceChoice[];
}

/** A source that reports its descriptor capabilities, or only the native-store flag (HS2-Y8GQEW). */
export interface NativeStoreSource {
  capabilities?: Pick<Capabilities, 'native_store'>;
}

/** Hot Sheet's own Markdown/Git store, from the descriptor capability rather than the provider id (HS2-Y8GQEW). */
export function isNativeStoreSource(source: NativeStoreSource | undefined): boolean {
  return source?.capabilities?.native_store === true;
}

/** Sources that queue durable provider edits, from the effective `write_behind` capability (HS2-Y8GQEW). */
export function writeBehindConnectionIds(sources: readonly TicketSourceChoice[] | undefined): string[] {
  return (sources ?? []).filter((source) => source.capabilities.write_behind).map((source) => source.connectionId);
}

/**
 * A remote server older than HS2-ADTBCY omits `native_store`; there the Markdown/Git store is the only `git` provider.
 * This parse boundary is the one place the client reads that id (HS2-Y8GQEW); everything else asks the capability.
 */
function withNativeStore(item: ProviderDescriptor): Capabilities {
  return item.capabilities.native_store === undefined
    ? { ...item.capabilities, native_store: item.provider === LEGACY_NATIVE_STORE_PROVIDER }
    : item.capabilities;
}

const LEGACY_NATIVE_STORE_PROVIDER = 'git';

/** Project the provider descriptors into the default source plus every addressable source. */
export function projectTicketSources(descriptors: readonly ProviderDescriptor[]): ProjectTicketSources | undefined {
  const selected = descriptors.find((item) => item.default) ?? descriptors.at(0);
  if (!selected) return undefined;
  const checkoutReviewRequired = descriptors.some(
    (item) => item.identity_review_required || item.identity_mismatch || item.store_unavailable,
  );
  const effectiveCapabilities = (item: ProviderDescriptor) => {
    const capabilities = withNativeStore(item);
    return checkoutReviewRequired ? { ...capabilities, create: false } : capabilities;
  };
  return {
    name: selected.display_name,
    capabilities: effectiveCapabilities(selected),
    connectionId: selected.connection_id,
    sources: descriptors.map((item) => ({
      connectionId: item.connection_id,
      name: item.display_name,
      provider: item.provider,
      locator: item.locator,
      capabilities: effectiveCapabilities(item),
      default: item === selected,
      color: item.color,
      unverifiedRecovery: item.unverified_recovery,
      identityReviewRequired: item.identity_review_required,
      identityMismatch: item.identity_mismatch,
      storeUnavailable: item.store_unavailable,
      ticketPrefix: item.ticket_prefix,
    })),
  };
}

/** Sources that accept new tickets, in descriptor order. */
export function writableTicketSources(project: ProjectTicketSources | undefined): TicketSourceChoice[] {
  return (project?.sources ?? []).filter(
    (source) =>
      source.capabilities.create &&
      !source.identityReviewRequired &&
      !source.identityMismatch &&
      !source.storeUnavailable,
  );
}

/**
 * The source a new ticket targets: the most recently used one for this project while it is still
 * writable, otherwise the default source when it is writable, otherwise the first writable source.
 * With no writable source it is the default source, so callers still see its `create: false`.
 */
export function resolveNewTicketSource(
  project: ProjectTicketSources | undefined,
  preferred?: string,
): TicketSourceChoice | undefined {
  const writable = writableTicketSources(project);
  return (
    (preferred ? writable.find((source) => source.connectionId === preferred) : undefined) ??
    writable.find((source) => source.default) ??
    writable.at(0) ??
    project?.sources.find((source) => source.default)
  );
}

/** Route explicitly whenever the selected source differs from the checkout default. */
export function newTicketCreationSourceId(
  project: ProjectTicketSources | undefined,
  target: TicketSourceChoice | undefined,
): string | undefined {
  return target && (writableTicketSources(project).length > 1 || !target.default) ? target.connectionId : undefined;
}

/**
 * Why a new ticket in `source` cannot start in Up Next, or undefined when it can (HS2-Y32T8A). Only the
 * descriptor's `up_next` capability decides, never the provider name.
 */
export function newTicketUpNextDisabledReason(
  source: Pick<TicketSourceChoice, 'name' | 'capabilities'> | undefined,
): string | undefined {
  return source?.capabilities.up_next === false ? `${source.name} tickets do not support Up Next.` : undefined;
}

/** Remember the source a ticket was just created in, per project, in memory only. */
export function rememberNewTicketSource(
  remembered: Readonly<Record<string, string>>,
  projectId: string,
  connectionId: string,
): Record<string, string> {
  return { ...remembered, [projectId]: connectionId };
}
