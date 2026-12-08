interface TicketMotionRow {
  rect: DOMRect;
  parent: string;
  container: HTMLElement;
  visual: HTMLElement;
  borderRadius: string;
}
export interface TicketMotionSnapshot {
  scope: string;
  rows: Map<string, TicketMotionRow>;
}

const LAYOUT_DURATION = 240,
  FADE_DURATION = 160,
  MAX_CAPTURED_ROWS = 100,
  // A collection filling in (a project or view loading into an empty list) brings many rows at once.
  // Ghost-fading each one clones it and forces a layout read per row, which locked the main thread
  // for seconds (HS2-8Y2XST); a bulk arrival renders directly and motion stays for ordinary ticket work.
  MAX_INCOMING_ANIMATIONS = 12,
  MOTION_EASING = 'cubic-bezier(.2,.8,.2,1)';
export const TICKET_MOTION_LAYER = '90';
const activeLayoutAnimations = new WeakMap<HTMLElement, Animation>();
const activeTicketAnimations = new Set<Animation>();

function trackTicketAnimation(animation: Animation) {
  activeTicketAnimations.add(animation);
  void animation.finished
    .catch(() => undefined)
    .finally(() => {
      activeTicketAnimations.delete(animation);
    });
  return animation;
}

/** Resolves after every ticket animation that is currently running has settled. */
export async function waitForTicketMotionSettled() {
  while (activeTicketAnimations.size)
    await Promise.all([...activeTicketAnimations].map((animation) => animation.finished.catch(() => undefined)));
}

function motionScope(root: ParentNode) {
  const workspace = root.querySelector<HTMLElement>('.app-shell__workspace'),
    collection = workspace?.querySelector<HTMLElement>(
      '[data-component="ticket-list"], [data-component="ticket-board"]',
    );
  return `${workspace?.dataset.presentation ?? ''}:${collection?.dataset.component ?? ''}`;
}
function scopedMotionScope(root: ParentNode, collectionKey: string) {
  const scope = motionScope(root);
  return collectionKey ? `${collectionKey}:${scope}` : scope;
}
function motionContainers(root: ParentNode) {
  return [...root.querySelectorAll<HTMLElement>('[data-component="ticket-list-row-container"]')].filter((container) =>
    Boolean(motionKey(ticketVisual(container))),
  );
}
function ticketVisual(container: HTMLElement) {
  return container.querySelector<HTMLElement>(':scope > [data-component="summary-row"][data-ticket-slug]');
}
/**
 * A row's motion identity: its `data-ticket-key` (the source-qualified id), or its slug where no key is
 * drawn. Two linked sources can share a slug, so the slug alone would pair one source's row with the
 * other's (HS2-XQH0MD).
 */
function motionKey(visual: HTMLElement | null | undefined) {
  return visual?.dataset.ticketKey ?? visual?.dataset.ticketSlug;
}
/** Selectors for the drawn row whose motion identity is `key`: keyed, or slug-only where no key is drawn. */
function rowSelectorsFor(document: Document, key: string) {
  const escaped = document.defaultView?.CSS.escape(key) ?? key;
  return [
    `[data-component="summary-row"][data-ticket-key="${escaped}"]`,
    `[data-component="summary-row"]:not([data-ticket-key])[data-ticket-slug="${escaped}"]`,
  ];
}
function parentKey(container: HTMLElement) {
  return (
    container.closest<HTMLElement>('[data-column-id]')?.dataset.columnId ??
    container.closest<HTMLElement>('[data-component="ticket-list"]')?.dataset.component ??
    ''
  );
}
/** Border radius per visual class within one measurement pass, so a pass reads computed style once
 * per row presentation rather than once per row (HS2-4B8Q5D). */
type RadiusCache = Map<string, string>;
function currentRow(container: HTMLElement, radii: RadiusCache): TicketMotionRow | undefined {
  const visual = ticketVisual(container);
  if (!visual) return undefined;
  let borderRadius = radii.get(visual.className);
  if (borderRadius === undefined) {
    borderRadius = container.ownerDocument.defaultView?.getComputedStyle(visual).borderRadius ?? '';
    radii.set(visual.className, borderRadius);
  }
  return { rect: container.getBoundingClientRect(), parent: parentKey(container), container, visual, borderRadius };
}

export function captureTicketMotion(root: ParentNode, collectionKey = ''): TicketMotionSnapshot {
  const rows = new Map<string, TicketMotionRow>(),
    containers = motionContainers(root);
  // Measuring and cloning an entire populated queue can monopolize the main thread for seconds when
  // search replaces the collection. Bulk changes render directly; motion remains for ordinary ticket work.
  if (containers.length > MAX_CAPTURED_ROWS) return { scope: '', rows };
  const radii: RadiusCache = new Map();
  for (const container of containers) {
    const row = currentRow(container, radii),
      key = motionKey(row?.visual);
    if (row && key) rows.set(key, row);
  }
  return { scope: scopedMotionScope(root, collectionKey), rows };
}

export function animateTicketMotion(
  before: TicketMotionSnapshot,
  root: ParentNode,
  reduceMotion = matchMedia('(prefers-reduced-motion: reduce)').matches,
  collectionKey = '',
) {
  if (reduceMotion || before.scope !== scopedMotionScope(root, collectionKey)) return;
  const containers = motionContainers(root);
  // Count a bulk arrival from keys alone: measuring every row first forced a style read per row
  // on warm project returns only to discard the result (HS2-KCXMAT).
  let arriving = 0,
    retained = 0,
    reparented = false;
  for (const container of containers) {
    const previous = before.rows.get(motionKey(ticketVisual(container)) ?? '');
    if (!previous) arriving += 1;
    else {
      retained += 1;
      if (!reparented && previous.parent !== parentKey(container)) reparented = true;
    }
  }
  if (arriving > MAX_INCOMING_ANIMATIONS) return;
  // Unchanged membership and columns produce no motion, so a render that only updated rows in
  // place (selection, edits) must not measure any of them (HS2-4B8Q5D).
  if (arriving === 0 && !reparented && retained === before.rows.size) return;
  const after = new Map<string, TicketMotionRow>(),
    radii: RadiusCache = new Map();
  for (const container of containers) {
    const row = currentRow(container, radii),
      key = motionKey(row?.visual);
    if (row && key) after.set(key, row);
  }
  const removed = [...before.rows].filter(([key]) => !after.has(key)),
    incoming = [...after].filter(([key]) => !before.rows.has(key)),
    removedParents = new Set(removed.map(([, row]) => row.parent));
  const layoutMotion = new Map<
    string,
    { current: TicketMotionRow; previous: TicketMotionRow; x: number; y: number; movedColumn: boolean }
  >();
  for (const [key, previous] of before.rows) {
    const current = after.get(key);
    if (!current) continue;
    const x = previous.rect.left - current.rect.left,
      y = previous.rect.top - current.rect.top;
    if (Math.abs(x) < 0.5 && Math.abs(y) < 0.5) continue;
    layoutMotion.set(key, { current, previous, x, y, movedColumn: previous.parent !== current.parent });
  }
  const crossColumn = [...layoutMotion.values()].filter((item) => item.movedColumn);
  if (removed.length === 0 && incoming.length === 0 && crossColumn.length === 0) return;
  const changedParents = new Set([
    ...removedParents,
    ...incoming.map(([, row]) => row.parent),
    ...crossColumn.flatMap((item) => [item.previous.parent, item.current.parent]),
  ]);
  for (const [key, previous] of removed) fadeRemovedTicket(key, previous);
  for (const { current, previous, x, y, movedColumn } of layoutMotion.values()) {
    if (movedColumn) {
      animateMovedTicket(current, x, y);
      continue;
    }
    if (!changedParents.has(previous.parent) || Math.abs(y) < 0.5) continue;
    animateLayout(current.container, y, removedParents.has(previous.parent) ? FADE_DURATION : 0);
  }
  for (const [key, row] of incoming) {
    const makesRoom = [...layoutMotion.values()].some(
      (item) => !item.movedColumn && Math.abs(item.y) >= 0.5 && item.current.parent === row.parent,
    );
    fadeIncomingTicket(key, row, makesRoom ? LAYOUT_DURATION : 0);
  }
}

function animateLayout(container: HTMLElement, y: number, delay: number) {
  activeLayoutAnimations.get(container)?.cancel();
  const animation = trackTicketAnimation(
    container.animate([{ transform: `translate(0px, ${y}px)` }, { transform: 'translate(0, 0)' }], {
      delay,
      duration: LAYOUT_DURATION,
      easing: MOTION_EASING,
      fill: 'backwards',
    }),
  );
  activeLayoutAnimations.set(container, animation);
  animation.finished
    .finally(() => {
      if (activeLayoutAnimations.get(container) === animation) activeLayoutAnimations.delete(container);
    })
    .catch(() => undefined);
}

function fadeRemovedTicket(key: string, previous: TicketMotionRow) {
  if (hasGhost(previous.container.ownerDocument, 'outgoing', key)) return;
  const ghost = previous.container.cloneNode(true) as HTMLElement;
  prepareGhost(ghost, key, previous.visual.dataset.ticketSlug ?? key, 'outgoing', previous.rect, previous.borderRadius);
  appendGhost(previous.container.ownerDocument, ghost, previous.rect);
  removeAfter(
    trackTicketAnimation(
      ghost.animate(
        [
          { opacity: 1, transform: 'scale(1)' },
          { opacity: 0, transform: 'scale(.985)' },
        ],
        { duration: FADE_DURATION, easing: 'ease-in' },
      ),
    ),
    ghost,
  );
}

function animateMovedTicket(current: TicketMotionRow, x: number, y: number) {
  const key = motionKey(current.visual) ?? '';
  if (hasGhost(current.container.ownerDocument, 'move', key)) return;
  const ghost = current.container.cloneNode(true) as HTMLElement,
    { visibility, hideRule } = hideRealTicket(current.container, key);
  prepareGhost(ghost, key, current.visual.dataset.ticketSlug ?? key, 'move', current.rect, current.borderRadius);
  appendGhost(current.container.ownerDocument, ghost, current.rect);
  const animation = trackTicketAnimation(
    ghost.animate(
      [
        { transform: `translate(${x}px, ${y}px)`, zIndex: TICKET_MOTION_LAYER },
        { transform: 'translate(0, 0)', zIndex: TICKET_MOTION_LAYER },
      ],
      { duration: LAYOUT_DURATION, easing: MOTION_EASING },
    ),
  );
  animation.finished
    .finally(() => {
      removeGhost(ghost);
      hideRule.remove();
      current.container.style.visibility = visibility;
    })
    .catch(() => {
      removeGhost(ghost);
      hideRule.remove();
      current.container.style.visibility = visibility;
    });
}

function fadeIncomingTicket(key: string, row: TicketMotionRow, delay: number) {
  if (hasGhost(row.container.ownerDocument, 'incoming', key)) return;
  const ghost = row.container.cloneNode(true) as HTMLElement,
    { visibility, hideRule } = hideRealTicket(row.container, key);
  prepareGhost(ghost, key, row.visual.dataset.ticketSlug ?? key, 'incoming', row.rect, row.borderRadius);
  appendGhost(row.container.ownerDocument, ghost, row.rect);
  const stopTracking = trackTicketPosition(row.container.ownerDocument, ghost, key);
  const animation = trackTicketAnimation(
    ghost.animate([{ opacity: 0 }, { opacity: 1 }], {
      delay,
      duration: FADE_DURATION,
      easing: 'ease-out',
      fill: 'backwards',
    }),
  );
  animation.finished
    .finally(() => {
      stopTracking();
      removeGhost(ghost);
      hideRule.remove();
      row.container.style.visibility = visibility;
    })
    .catch(() => {
      stopTracking();
      removeGhost(ghost);
      hideRule.remove();
      row.container.style.visibility = visibility;
    });
}

function hideRealTicket(container: HTMLElement, key: string) {
  const visibility = container.style.visibility,
    hideRule = container.ownerDocument.createElement('style'),
    rows = rowSelectorsFor(container.ownerDocument, key)
      .map((row) => `> ${row}`)
      .join(', ');
  hideRule.dataset.ticketMotionHide = key;
  // Only this key's row hides; a sibling source's row with the same slug stays visible (HS2-XQH0MD).
  hideRule.textContent = `[data-component="ticket-list-row-container"]:has(${rows}){visibility:hidden!important}`;
  container.ownerDocument.head.append(hideRule);
  container.style.visibility = 'hidden';
  return { visibility, hideRule };
}

function prepareGhost(
  ghost: HTMLElement,
  key: string,
  slug: string,
  kind: 'move' | 'incoming' | 'outgoing',
  rect: DOMRect,
  borderRadius: string,
) {
  ghost.ariaHidden = 'true';
  ghost.inert = true;
  ghost.dataset.ticketMotionGhost = kind;
  ghost.dataset.ticketMotionKey = key;
  ghost.dataset.ticketMotionSlug = slug;
  isolateGhostText(ghost);
  for (const element of [ghost, ...ghost.querySelectorAll<HTMLElement>('*')]) {
    delete element.dataset.ticketSlug;
    delete element.dataset.ticketKey;
    delete element.dataset.component;
    delete element.dataset.action;
    delete element.dataset.attachmentDropTarget;
    delete element.dataset.key;
    element.removeAttribute('role');
    element.removeAttribute('tabindex');
    element.removeAttribute('aria-selected');
    element.removeAttribute('aria-label');
    element.removeAttribute('draggable');
    element.removeAttribute('id');
  }
  const visual = ghost.querySelector<HTMLElement>('.ticket-list-row');
  if (visual && borderRadius) visual.style.borderRadius = borderRadius;
  ghost.style.cssText = `position:fixed;z-index:${TICKET_MOTION_LAYER};pointer-events:none;margin:0;left:${rect.left}px;top:${rect.top}px;width:${rect.width}px;height:${rect.height}px;will-change:transform,opacity`;
}

function isolateGhostText(ghost: HTMLElement) {
  const createWalker = (
    ghost.ownerDocument as unknown as { createTreeWalker?: Document['createTreeWalker'] }
  ).createTreeWalker?.bind(ghost.ownerDocument);
  if (createWalker) {
    const walker = createWalker(ghost, NodeFilter.SHOW_TEXT),
      nodes: Text[] = [];
    let node = walker.nextNode();
    while (node) {
      if (node.textContent?.trim()) nodes.push(node as Text);
      node = walker.nextNode();
    }
    for (const textNode of nodes) {
      const visualText = ghost.ownerDocument.createElement('span');
      visualText.dataset.ticketMotionVisualText = textNode.data;
      textNode.replaceWith(visualText);
    }
  } else
    for (const element of ghost.querySelectorAll<HTMLElement>('*'))
      if (element.childElementCount === 0 && element.textContent) {
        element.dataset.ticketMotionVisualText = element.textContent;
        element.textContent = '';
      }
  const style = ghost.ownerDocument.createElement('style');
  style.textContent =
    '[data-ticket-motion-ghost] [data-ticket-motion-visual-text]::before{content:attr(data-ticket-motion-visual-text)}';
  ghost.prepend(style);
}

function hasGhost(document: Document, kind: string, key: string) {
  return [...document.querySelectorAll<HTMLElement>('[data-ticket-motion-ghost]')].some(
    (existing) => existing.dataset.ticketMotionGhost === kind && existing.dataset.ticketMotionKey === key,
  );
}

function trackTicketPosition(document: Document, ghost: HTMLElement, key: string) {
  const view = document.defaultView;
  if (!view?.requestAnimationFrame) return () => undefined;
  let frame = 0;
  const update = () => {
    const visual = document.querySelector<HTMLElement>(rowSelectorsFor(document, key).join(', ')),
      container = visual?.closest<HTMLElement>('[data-component="ticket-list-row-container"]');
    if (container) {
      placeGhost(ghost, container.getBoundingClientRect());
    }
    frame = view.requestAnimationFrame(update);
  };
  frame = view.requestAnimationFrame(update);
  return () => {
    view.cancelAnimationFrame(frame);
  };
}

function appendGhost(document: Document, ghost: HTMLElement, rect: DOMRect) {
  for (const existing of document.querySelectorAll<HTMLElement>('[data-ticket-motion-ghost]'))
    if (
      existing.dataset.ticketMotionGhost === ghost.dataset.ticketMotionGhost &&
      existing.dataset.ticketMotionKey === ghost.dataset.ticketMotionKey
    )
      removeGhost(existing);
  const workspace = document.querySelector<HTMLElement>('.app-shell__workspace');
  if (!workspace) {
    document.body.append(ghost);
    return;
  }
  const workspaceBounds = workspace.getBoundingClientRect(),
    drawer = document.querySelector<HTMLElement>('[data-region-id="app-bottom-drawer"][data-collapsed="false"]'),
    drawerTop = drawer?.getBoundingClientRect().top ?? workspaceBounds.bottom,
    bounds = {
      left: workspaceBounds.left,
      top: workspaceBounds.top,
      width: workspaceBounds.width,
      height: Math.max(0, Math.min(workspaceBounds.bottom, drawerTop) - workspaceBounds.top),
    },
    layer = document.createElement('div');
  layer.dataset.ticketMotionLayer = '';
  layer.ariaHidden = 'true';
  layer.style.cssText = `position:fixed;z-index:${TICKET_MOTION_LAYER};pointer-events:none;overflow:hidden;left:${bounds.left}px;top:${bounds.top}px;width:${bounds.width}px;height:${bounds.height}px`;
  layer.append(ghost);
  document.body.append(layer);
  placeGhost(ghost, rect);
}

function placeGhost(ghost: HTMLElement, rect: DOMRect) {
  const layer = ghost.parentElement?.dataset.ticketMotionLayer !== undefined ? ghost.parentElement : undefined,
    bounds = layer?.getBoundingClientRect();
  ghost.style.position = bounds ? 'absolute' : 'fixed';
  ghost.style.left = `${rect.left - (bounds?.left ?? 0)}px`;
  ghost.style.top = `${rect.top - (bounds?.top ?? 0)}px`;
  ghost.style.width = `${rect.width}px`;
  ghost.style.height = `${rect.height}px`;
}
function removeGhost(ghost: HTMLElement) {
  const layer = ghost.parentElement?.dataset.ticketMotionLayer !== undefined ? ghost.parentElement : undefined;
  ghost.remove();
  layer?.remove();
}
function removeAfter(animation: Animation, element: HTMLElement) {
  animation.finished
    .finally(() => {
      removeGhost(element);
    })
    .catch(() => {
      removeGhost(element);
    });
}
