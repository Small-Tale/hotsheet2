export interface AttachmentReference {
  ticket?: string;
  filename: string;
  id?: string;
}
export interface AttachmentReferenceContext {
  baseUrl?: string;
  checkout: string;
  /** The URL ticket segment of the ticket whose text holds the references. */
  ticket: string;
  attachments?: readonly { ticket?: string; filename: string; id?: string }[];
  /** Maps a written `[ticket]` reference to its URL ticket segment (HS2-RCPSV6); identity when absent. */
  resolveTicket?: (reference: string) => string;
}

/** The fields that identify a ticket row across linked sources (HS2-RCPSV6). */
export interface AttachmentTicketRow {
  readonly qualified_id: string;
  readonly slug: string;
  readonly connection_id: string;
}

/**
 * The row an attachment ticket reference names (HS2-RCPSV6). Two linked sources can share a slug, so
 * a qualified id wins outright; a slug prefers the owning ticket, then the owner's own source, then
 * the first listed row (the single-source answer).
 */
export function resolveAttachmentTicket(
  reference: string,
  owner: AttachmentTicketRow | undefined,
  rows: readonly AttachmentTicketRow[],
): AttachmentTicketRow | undefined {
  if (owner && reference === owner.qualified_id) return owner;
  const qualified = rows.find((row) => row.qualified_id === reference);
  if (qualified) return qualified;
  if (owner && reference === owner.slug) return owner;
  const matches = rows.filter((row) => row.slug === reference);
  return (owner && matches.find((row) => row.connection_id === owner.connection_id)) ?? matches[0];
}

/**
 * The ticket segment an attachment URL names for `reference` (HS2-RCPSV6): the slug while only one
 * known row carries it, so single-source URLs are unchanged, else the qualified id, which the
 * server requires once the slug is ambiguous across a checkout's sources.
 */
export function attachmentTicketSegment(
  reference: string,
  owner: AttachmentTicketRow | undefined,
  rows: readonly AttachmentTicketRow[],
): string {
  const row = resolveAttachmentTicket(reference, owner, rows);
  if (!row) return reference;
  const shared = new Set(rows.filter((item) => item.slug === row.slug).map((item) => item.qualified_id));
  if (owner?.slug === row.slug) shared.add(owner.qualified_id);
  return shared.size > 1 ? row.qualified_id : row.slug;
}

/** Whether an attachment ticket reference names `ticket` itself, by qualified id or slug (HS2-RCPSV6). */
export function namesAttachmentTicket(reference: string | undefined, ticket: AttachmentTicketRow): boolean {
  return reference === ticket.qualified_id || reference === ticket.slug;
}

/** The URL ticket segment a reference resolves to in `context` (HS2-RCPSV6). */
export function attachmentReferenceTicket(context: AttachmentReferenceContext, reference: AttachmentReference): string {
  return reference.ticket ? (context.resolveTicket?.(reference.ticket) ?? reference.ticket) : context.ticket;
}

const IMAGE_EXTENSIONS = new Set(['avif', 'bmp', 'gif', 'ico', 'jpeg', 'jpg', 'png', 'svg', 'webp']);
const VIDEO_EXTENSIONS = new Set(['m4v', 'mov', 'mp4', 'ogv', 'webm']);

export function isImageAttachment(filename: string): boolean {
  const extension = filename.split('.').pop()?.toLocaleLowerCase();
  return Boolean(extension && IMAGE_EXTENSIONS.has(extension));
}

export function isVideoAttachment(filename: string): boolean {
  const extension = filename.split('.').pop()?.toLocaleLowerCase();
  return Boolean(extension && VIDEO_EXTENSIONS.has(extension));
}

export function isGalleryMediaAttachment(filename: string): boolean {
  return isImageAttachment(filename) || isVideoAttachment(filename);
}

export function parseAttachmentReference(value: string): AttachmentReference | undefined {
  const match = /^attachment:(?:\[([^\]]+)\])?(.+)$/.exec(value.trim());
  const filename = match?.[2]?.trim();
  if (!filename) return undefined;
  return { ticket: match?.[1]?.trim() || undefined, filename };
}

export function attachmentReferenceUrl(context: AttachmentReferenceContext, reference: AttachmentReference): string {
  const base = context.baseUrl ?? '';
  const ticket = attachmentReferenceTicket(context, reference),
    attachment = reference.id ? encodeURIComponent(reference.id) : `by-name/${encodeURIComponent(reference.filename)}`;
  return `${base}/checkouts/${encodeURIComponent(context.checkout)}/tickets/${encodeURIComponent(ticket)}/attachments/${attachment}`;
}

function resolveKnownAttachment(
  context: AttachmentReferenceContext,
  reference: AttachmentReference,
): AttachmentReference {
  const ticket = attachmentReferenceTicket(context, reference);
  const matched = context.attachments
    ?.filter((item) => (item.ticket ?? context.ticket) === ticket && reference.filename.startsWith(item.filename))
    .sort((a, b) => b.filename.length - a.filename.length)[0];
  if (matched) return { ticket: reference.ticket, filename: matched.filename, id: matched.id };
  const proseFallback = reference.filename.replace(/[.,;:!?]+$/, '');
  return proseFallback ? { ticket: reference.ticket, filename: proseFallback } : reference;
}

export function expandAttachmentReferences(source: string, context?: AttachmentReferenceContext): string {
  if (!context) return source;
  const resolve = (raw: string, label?: string, image = false, autoPreview = true) => {
    const parsed = parseAttachmentReference(raw),
      reference = parsed && resolveKnownAttachment(context, parsed);
    if (!reference) return undefined;
    const url = attachmentReferenceUrl(context, reference),
      escapeBackticks = (value: string) => value.replaceAll('`', '\\`'),
      text = escapeBackticks(label || reference.filename),
      suffix = parsed.filename.slice(reference.filename.length),
      canonical = escapeBackticks(`attachment:${reference.ticket ? `[${reference.ticket}]` : ''}${reference.filename}`);
    const link =
      image || (autoPreview && isImageAttachment(reference.filename))
        ? `![${text}](${url} "${canonical}")`
        : `[${text}](${url} "${canonical}")`;
    return `${link}${suffix}`;
  };
  return source
    .replace(
      /(?<!`)(^|\s)(attachment:(?:\[[^\]]+\])?[A-Za-z0-9_.@+()-]+)/gm,
      (whole, prefix: string, raw: string) => `${prefix}${resolve(raw) ?? raw}`,
    )
    .replace(
      /(?<!`)(`+)( ?)(attachment:(?:\[[^\]]+\])?[^\n]*?)\2\1(?!`)/g,
      (whole, delimiter: string, padding: string, raw: string) => resolve(raw.trim()) ?? whole,
    )
    .replace(
      /(!?)\[([^\]]*)\]\((attachment:(?:\[[^\]]+\])?[^)]+)\)/g,
      (whole, bang: string, label: string, raw: string) => resolve(raw, label, bang === '!', false) ?? whole,
    );
}

export function attachmentReferences(source: string, context?: AttachmentReferenceContext): AttachmentReference[] {
  const references: AttachmentReference[] = [];
  const seen = new Set<string>();
  const add = (raw: string) => {
    const parsed = parseAttachmentReference(raw),
      resolved = parsed && context ? resolveKnownAttachment(context, parsed) : parsed;
    if (!resolved) return;
    const reference: AttachmentReference = resolved.ticket
        ? { ticket: resolved.ticket, filename: resolved.filename }
        : { filename: resolved.filename },
      key = `${reference.ticket ?? ''}\0${reference.filename}`;
    if (!seen.has(key)) {
      seen.add(key);
      references.push(reference);
    }
  };
  for (const [, value] of source.matchAll(/(?<!`)(?:^|\s)(attachment:(?:\[[^\]]+\])?[A-Za-z0-9_.@+()-]+)/gm))
    if (value) add(value);
  for (const match of source.matchAll(/(?<!`)(`+)( ?)(attachment:(?:\[[^\]]+\])?[^\n]*?)\2\1(?!`)/g))
    if (match[3]) add(match[3].trim());
  for (const [, value] of source.matchAll(/!?\[[^\]]*\]\((attachment:(?:\[[^\]]+\])?[^)]+)\)/g)) if (value) add(value);
  return references;
}
