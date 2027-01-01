import '@xterm/xterm/css/xterm.css';

import { isPopupMenuOpen } from '@kerfjs/ui/popup-menu';
import { FitAddon } from '@xterm/addon-fit';
import { SearchAddon } from '@xterm/addon-search';
import { WebglAddon } from '@xterm/addon-webgl';
import { Terminal } from '@xterm/xterm';

import { automaticInputFocusAllowed, isMobileViewport } from './mobile-layout';
import {
  DEFAULT_MOBILE_TERMINAL_COLUMNS,
  MOBILE_TERMINAL_COLUMNS_CHANGE_EVENT,
  normalizeMobileTerminalColumns,
} from './mobile-terminal-columns';
import { TERMINAL_CLEAR_EVENT } from './terminal-clear';
import {
  TERMINAL_EDIT_MENU_EVENT,
  TERMINAL_PASTE_EVENT,
  TERMINAL_READ_TEXT_EVENT,
  terminalBufferText,
  type TerminalEditMenuDetail,
  type TerminalPasteDetail,
  type TerminalReadTextDetail,
} from './terminal-clipboard';
import { conptyRepaintAlignment, createOrderedTerminalWriter, splitConptyRepaints } from './terminal-conpty-replay';
import {
  applyTerminalModifiersToText,
  encodeTerminalKey,
  NO_TERMINAL_MODIFIERS,
  TERMINAL_KEY_EVENT,
  type TerminalModifiers,
  terminalModifiersActive,
  type TerminalSpecialKey,
} from './terminal-keys';
import { onTerminalLimitsChange } from './terminal-limits';
import { createLongPressController } from './terminal-long-press';
import { terminalAnswersQueries, trackTerminalUserInput } from './terminal-query-replies';
import {
  createTerminalInboundSequencer,
  nextTerminalStreamPosition,
  TERMINAL_REPLAY_TAIL_BYTES,
  terminalAttachUrl,
  type TerminalInbound,
  terminalProgressiveReplayDefault,
  terminalReplayCompressionSupported,
  terminalReplayMaxBytes,
  type TerminalStreamPosition,
} from './terminal-replay-stream';
import {
  TERMINAL_SEARCH_EVENT,
  TERMINAL_SEARCH_HIGHLIGHT_LIMIT,
  TERMINAL_SEARCH_MINIMUM_CONTRAST,
  TERMINAL_SEARCH_READY_EVENT,
  TERMINAL_SEARCH_RESULTS_EVENT,
  type TerminalSearchDetail,
  type TerminalSearchResults,
} from './terminal-search';
import {
  followTerminalTheme,
  inverseSearchMatchContrastCss,
  resolveTerminalSearchDecorations,
  resolveTerminalTheme,
  type TerminalSearchDecorationColors,
  terminalSelectionOpaqueColors,
  watchTerminalScheme,
} from './terminal-theme';
import { registerTerminalTicketLinkProvider } from './terminal-ticket-links';
import { createTerminalLineScroller, createTouchScrollController } from './terminal-touch-scroll';
import { createTouchSelectionController } from './terminal-touch-selection';
import {
  bufferTerminalInput,
  focusYieldsToNewTerminal,
  isTerminalReplacementReplay,
  parseTerminalSizeMessage,
  stripLeadingZshPromptEolMark,
  TERMINAL_DASHBOARD_COLS,
  TERMINAL_DASHBOARD_FONT_SIZE,
  TERMINAL_DASHBOARD_LINE_HEIGHT,
  TERMINAL_DASHBOARD_ROWS,
  TERMINAL_DRAWER_RESIZE_END_EVENT,
  TERMINAL_FOCUS_RETRY_MS,
  TERMINAL_FONT_FAMILY,
  TERMINAL_INITIAL_FOCUS_WINDOW_MS,
  TERMINAL_INPUT_PROBE_TIMEOUT_MS,
  TERMINAL_INTERACTION_CLAIM_INTERVAL_MS,
  TERMINAL_PING_INTERVAL_MS,
  TERMINAL_PREVIEW_NATURAL_HEIGHT,
  TERMINAL_PREVIEW_NATURAL_WIDTH,
  TERMINAL_RAIL_RESIZE_END_EVENT,
  TERMINAL_USER_INPUT_EVENTS,
  TERMINAL_VIEWPORT_PARK_EVENT,
  TERMINAL_VIEWPORT_PRESENTATION_EVENT,
  TERMINAL_VIEWPORT_REPARENT_EVENT,
  TERMINAL_VIEWPORT_RESUME_EVENT,
  terminalDedicatedGridSize,
  terminalDisplayGrid,
  terminalFittedFontSize,
  terminalGestureClaimAtMount,
  terminalGestureClaimDue,
  terminalInputNeedsProbe,
  terminalInverseScalePercent,
  terminalLivenessFrame,
  terminalMirrorsPty,
  terminalMobileOwnRows,
  terminalPhysicalScale,
  terminalPing,
  terminalPreviewGridAspect,
  terminalPreviewScale,
  terminalReconnectDelay,
  terminalResizeClaim,
  terminalResizeHold,
  terminalScrollbackLimit,
  terminalShouldUseWebgl,
  terminalSocketEnded,
  terminalSocketStale,
  terminalTileLayout,
  terminalTileSizing,
  terminalUsesMobile80xM,
  terminalViewportClaimsSizing,
  type TerminalViewportPresentationDetail,
  terminalViewportScale,
  terminalWindowsPty,
} from './terminal-viewport';

type OwnTerminalResource = (dispose: () => void) => void;

// Reset modes, erase scrollback + the visible display, and home the cursor in the same parser
// batch as the authoritative replay. RIS alone does not erase every xterm buffer row.
const TERMINAL_RESET_BYTES = new Uint8Array([
  0x1b, 0x63, 0x1b, 0x5b, 0x33, 0x4a, 0x1b, 0x5b, 0x32, 0x4a, 0x1b, 0x5b, 0x48,
]);

function terminalReplacementPayload(value: Uint8Array<ArrayBuffer>): Uint8Array<ArrayBuffer> {
  const replacement = new Uint8Array(TERMINAL_RESET_BYTES.length + value.length);
  replacement.set(TERMINAL_RESET_BYTES);
  replacement.set(value, TERMINAL_RESET_BYTES.length);
  return replacement;
}

/** Returns-to-bottom an inert tile may try per resize or presentation change (HS2-7JS89G). */
const TILE_FOLLOW_ATTEMPTS = 3;

function resizeTerminalPreservingScroll(terminal: Terminal, cols: number, rows: number): void {
  if (terminal.cols === cols && terminal.rows === rows) return;
  const buffer = terminal.buffer.active,
    marker =
      buffer.viewportY < buffer.baseY
        ? terminal.registerMarker(buffer.viewportY - buffer.baseY - buffer.cursorY)
        : undefined;
  terminal.resize(cols, rows);
  if (marker) {
    if (marker.line >= 0) terminal.scrollToLine(marker.line);
    marker.dispose();
  }
}

function mountWithCleanup(initialize: (own: OwnTerminalResource) => void): () => void {
  const cleanups: Array<() => void> = [];
  const dispose = () => {
    for (const cleanup of cleanups.splice(0).reverse()) cleanup();
  };
  try {
    initialize((cleanup) => cleanups.push(cleanup));
  } catch (error) {
    dispose();
    throw error;
  }
  return dispose;
}

/** Keep a mounted emulator's history limit current without replacing its terminal instance. */
function followTerminalScrollback(element: HTMLElement, terminal: Terminal, fixedDashboardGrid: boolean): () => void {
  return onTerminalLimitsChange(() => {
    const limit = terminalScrollbackLimit(element.dataset.displayMode, fixedDashboardGrid);
    if (terminal.options.scrollback !== limit) terminal.options.scrollback = limit;
    element.dataset.scrollbackLimit = String(limit);
  });
}

/**
 * Scales a `scaled-preview` viewport's fixed 1280×768 canvas to fit its frame (the parent), the
 * dashboard tile's preview-scale contract. Every scaled preview takes it, with or without the
 * dashboard's 80×24 grid policy, so a TerminalPreview never shows a native-size crop (HS2-S7E53Q).
 */
// The canvas footprint of each mirroring preview's grid: it is anchored top-left and fills the canvas
// along one axis only, so the frame fits this footprint rather than the whole canvas (HS2-RBS46R).
const previewGridFootprints = new WeakMap<HTMLElement, { width: number; height: number }>();
/** Distinct scopes for each viewport's search contrast rules (HS2-1930X3). */
let searchContrastScopes = 0;

/**
 * Records a mirroring preview's fitted grid, then publishes its aspect as
 * `--terminal-preview-grid-aspect` on the TerminalPreview's positioned container (and
 * `data-grid-aspect` on the preview root), so the container can give the frame the grid's own aspect
 * and the grid fills it on both axes (HS2-RBS46R). The screen's untransformed size does not depend on
 * the frame, so resizing the frame from this value cannot feed back into it.
 */
function publishPreviewGrid(element: HTMLElement, screen: HTMLElement, gridScale: number): void {
  previewGridFootprints.set(element, {
    width: screen.offsetWidth * gridScale,
    height: screen.offsetHeight * gridScale,
  });
  const preview = element.closest<HTMLElement>('[data-component="terminal-preview"]'),
    container = preview?.parentElement,
    aspect = terminalPreviewGridAspect(screen.offsetWidth, screen.offsetHeight);
  if (!preview || !container || aspect === undefined) return;
  const value = String(aspect);
  if (preview.dataset.gridAspect === value) return;
  preview.dataset.gridAspect = value;
  container.style.setProperty('--terminal-preview-grid-aspect', value);
}

/**
 * Scales a `scaled-preview` viewport's fixed 1280×768 canvas to fit its frame (the parent), the
 * dashboard tile's preview-scale contract. Every scaled preview takes it, with or without the
 * dashboard's 80×24 grid policy, so a TerminalPreview never shows a native-size crop (HS2-S7E53Q).
 * A mirroring preview fits its grid's footprint instead, so the grid (not the canvas's empty margin)
 * meets the frame; the frame clips only that empty margin (HS2-RBS46R).
 */
function applyScaledPreviewTransform(element: HTMLElement): number {
  const frame = element.parentElement,
    footprint = previewGridFootprints.get(element),
    scale = terminalPreviewScale(
      frame?.clientWidth ?? 0,
      frame?.clientHeight ?? 0,
      footprint?.width ?? TERMINAL_PREVIEW_NATURAL_WIDTH,
      footprint?.height ?? TERMINAL_PREVIEW_NATURAL_HEIGHT,
    );
  element.style.transform = `scale(${scale})`;
  element.dataset.previewScale = String(scale);
  return scale;
}

export function mountStaticTerminalViewportRuntime(
  element: HTMLElement,
  options: { output: string; autoFocus?: boolean },
): () => void {
  return mountWithCleanup((own) => {
    initializeStaticTerminalViewport(element, options, own);
  });
}

function initializeStaticTerminalViewport(
  element: HTMLElement,
  { output, autoFocus = false }: { output: string; autoFocus?: boolean },
  own: OwnTerminalResource,
): void {
  const scaledPreview = element.dataset.displayMode === 'scaled-preview',
    fixedDashboardGrid = element.dataset.gridPolicy === 'dashboard-80x24',
    // A demo TerminalPreview renders the mirroring preview's 80×24 fallback grid (HS2-XHBDRV).
    mirrorPtyGrid = scaledPreview && !fixedDashboardGrid,
    fixedGrid =
      fixedDashboardGrid || mirrorPtyGrid || Boolean(element.closest('[data-fixed-aspect-terminal-card="magnified"]')),
    theme = resolveTerminalTheme(element);
  if (scaledPreview) {
    element.style.width = `${TERMINAL_PREVIEW_NATURAL_WIDTH}px`;
    element.style.height = `${TERMINAL_PREVIEW_NATURAL_HEIGHT}px`;
    element.dataset.naturalSize = `${TERMINAL_PREVIEW_NATURAL_WIDTH}x${TERMINAL_PREVIEW_NATURAL_HEIGHT}`;
  }
  const terminal = new Terminal({
    ...(fixedGrid
      ? { cols: TERMINAL_DASHBOARD_COLS, rows: TERMINAL_DASHBOARD_ROWS, lineHeight: TERMINAL_DASHBOARD_LINE_HEIGHT }
      : {}),
    cursorBlink: !scaledPreview,
    disableStdin: scaledPreview,
    convertEol: false,
    scrollback: terminalScrollbackLimit(element.dataset.displayMode, fixedDashboardGrid || !scaledPreview),
    fontFamily: TERMINAL_FONT_FAMILY,
    fontSize: fixedGrid ? TERMINAL_DASHBOARD_FONT_SIZE : 12,
    theme,
  });
  own(() => {
    terminal.dispose();
  });
  own(followTerminalTheme(element, terminal));
  own(followTerminalScrollback(element, terminal, fixedDashboardGrid || !scaledPreview));
  terminal.open(element);
  const fit = new FitAddon();
  terminal.loadAddon(fit);
  element.dataset.renderer = 'dom';
  element.dataset.connection = 'connected';
  element.dataset.driving = 'true';
  element.dataset.ptySize = `${terminal.cols}x${terminal.rows}`;
  element.dataset.gridSize = `${terminal.cols}x${terminal.rows}`;
  element.dataset.sizingFocus = String(terminalViewportClaimsSizing(scaledPreview, fixedDashboardGrid));
  element.dataset.viewportVisible = 'true';
  if (fixedGrid) {
    element.dataset.fontSize = String(TERMINAL_DASHBOARD_FONT_SIZE);
    element.dataset.letterSpacing = '0';
    element.dataset.lineHeight = String(TERMINAL_DASHBOARD_LINE_HEIGHT);
  }
  element.dataset.scrollbackLimit = String(
    terminalScrollbackLimit(element.dataset.displayMode, fixedDashboardGrid || !scaledPreview),
  );
  element.dataset.geometryReady = 'false';
  let frame: number | undefined,
    disposed = false,
    initialFocusPending = autoFocus;
  own(() => {
    disposed = true;
    if (frame !== undefined) window.cancelAnimationFrame(frame);
  });
  const fill = () => {
    frame = undefined;
    if (disposed || !terminal.element) return;
    const screen = terminal.element.querySelector<HTMLElement>('.xterm-screen');
    if (!screen || screen.offsetWidth <= 0 || screen.offsetHeight <= 0) return;
    const target = element.parentElement ?? element;
    if (!fixedGrid) {
      fit.fit();
      terminal.element.style.transform = '';
      if (scaledPreview) applyScaledPreviewTransform(element);
      element.dataset.scale = '1';
      element.dataset.physicalScale = '1';
      element.dataset.ptySize = `${terminal.cols}x${terminal.rows}`;
      element.dataset.gridSize = `${terminal.cols}x${terminal.rows}`;
      element.dataset.geometryReady = 'true';
      if (initialFocusPending) {
        initialFocusPending = false;
        if (focusYieldsToNewTerminal(document.activeElement)) terminal.focus();
      }
      return;
    }
    // A mirroring preview fills its fixed 1280×768 canvas, which then scales to the frame.
    const scale = mirrorPtyGrid
      ? terminalPhysicalScale(
          screen.offsetWidth,
          screen.offsetHeight,
          TERMINAL_PREVIEW_NATURAL_WIDTH - 1,
          TERMINAL_PREVIEW_NATURAL_HEIGHT - 1,
        )
      : terminalPhysicalScale(
          screen.offsetWidth,
          screen.offsetHeight,
          Math.max(1, target.clientWidth - 1),
          Math.max(1, target.clientHeight - 1),
        );
    if (scale <= 0) return;
    if (mirrorPtyGrid) {
      terminal.element.style.transformOrigin = 'top left';
      publishPreviewGrid(element, screen, scale);
      applyScaledPreviewTransform(element);
    }
    terminal.element.style.transform = `scale(${scale})`;
    element.dataset.scale = String(scale);
    element.dataset.physicalScale = String(scale);
    element.dataset.geometryReady = 'true';
    if (initialFocusPending) {
      initialFocusPending = false;
      if (focusYieldsToNewTerminal(document.activeElement)) terminal.focus();
    }
  };
  const schedule = () => {
    if (frame === undefined) frame = window.requestAnimationFrame(fill);
  };
  const render = terminal.onRender(schedule);
  own(() => {
    render.dispose();
  });
  const resize = new ResizeObserver(schedule);
  own(() => {
    resize.disconnect();
  });
  resize.observe(element.parentElement ?? element);
  terminal.write(output, schedule);
  schedule();
  const focus = () => {
    terminal.focus();
  };
  if (!scaledPreview) {
    element.addEventListener('click', focus);
    own(() => {
      element.removeEventListener('click', focus);
    });
  }
}

type TerminalRuntimeOptions = {
  url: string;
  viewerId: string;
  autoFocus?: boolean;
  initialTilePresentation?: boolean;
  onTicketReference?: (reference: string) => void;
  mobileColumns?: () => number;
  /** Sticky key-bar modifiers (HS2-CKS78M): read on each key, consumed after a one-shot applies. */
  modifiers?: { current: () => TerminalModifiers; consume: () => void };
  progressiveReplay?: boolean;
};

export function mountTerminalViewportRuntime(element: HTMLElement, options: TerminalRuntimeOptions): () => void {
  return mountWithCleanup((own) => {
    initializeTerminalViewport(element, options, own);
  });
}

function initializeTerminalViewport(
  element: HTMLElement,
  {
    url,
    viewerId,
    autoFocus: requestedAutoFocus = false,
    initialTilePresentation = false,
    onTicketReference,
    mobileColumns,
    modifiers,
    progressiveReplay = terminalProgressiveReplayDefault(url),
  }: TerminalRuntimeOptions,
  own: OwnTerminalResource,
): void {
  const autoFocus = requestedAutoFocus && !initialTilePresentation && automaticInputFocusAllowed(window.innerWidth);
  const scaledPreview = element.dataset.displayMode === 'scaled-preview',
    fixedDashboardGrid = element.dataset.gridPolicy === 'dashboard-80x24',
    insideMagnified = () => Boolean(element.closest('[data-fixed-aspect-terminal-card="magnified"]')),
    settledResize = element.classList.contains('terminal-viewport--dedicated'),
    // Live, because a reparented viewport can leave or enter the drawer (HS2-AMNNBR).
    insideDrawer = () => Boolean(element.closest('[data-region-id="app-bottom-drawer"]')),
    // A non-claiming preview (no grid policy) mirrors the borrowed PTY's grid at the dashboard font
    // and scales it to fill the canvas, so its glyphs stay legible (HS2-XHBDRV).
    mirrorPtyGrid = scaledPreview && !fixedDashboardGrid,
    fixedGrid = fixedDashboardGrid || mirrorPtyGrid,
    initialFixedGrid = fixedGrid || insideMagnified();
  // An adopted drawer/tile emulator was constructed before magnification. Its grid policy must
  // follow its current presentation, while its emulator and socket remain the same instance.
  const fixedPresentation = () => fixedGrid || insideMagnified();
  const theme = resolveTerminalTheme(element);
  if (scaledPreview) {
    element.style.width = `${TERMINAL_PREVIEW_NATURAL_WIDTH}px`;
    element.style.height = `${TERMINAL_PREVIEW_NATURAL_HEIGHT}px`;
    element.dataset.naturalSize = `${TERMINAL_PREVIEW_NATURAL_WIDTH}x${TERMINAL_PREVIEW_NATURAL_HEIGHT}`;
  }
  const scrollback = terminalScrollbackLimit(element.dataset.displayMode, fixedDashboardGrid || insideMagnified());
  element.dataset.scrollbackLimit = String(scrollback);
  // A magnified terminal stays unpainted until its first geometry pass: under a busy main thread its
  // first frames could otherwise show the emulator at its constructor size (HS2-MHPHZB). Dedicated
  // drawer terminals stay paintable (and focusable) from mount.
  if (insideMagnified() && element.dataset.geometryReady !== 'true') element.dataset.geometryReady = 'false';
  if (initialFixedGrid) {
    if (element.dataset.geometryReady !== 'true') element.dataset.geometryReady = 'false';
    element.dataset.fontSize = String(TERMINAL_DASHBOARD_FONT_SIZE);
    element.dataset.letterSpacing = '0';
    element.dataset.lineHeight = String(TERMINAL_DASHBOARD_LINE_HEIGHT);
  }
  const terminal = new Terminal({
      ...(initialFixedGrid
        ? { cols: TERMINAL_DASHBOARD_COLS, rows: TERMINAL_DASHBOARD_ROWS, lineHeight: TERMINAL_DASHBOARD_LINE_HEIGHT }
        : {}),
      cursorBlink: !scaledPreview,
      disableStdin: scaledPreview,
      convertEol: false,
      scrollback,
      fontFamily: TERMINAL_FONT_FAMILY,
      fontSize: initialFixedGrid ? TERMINAL_DASHBOARD_FONT_SIZE : 12,
      theme,
    }),
    fit = new FitAddon();
  own(() => {
    terminal.dispose();
  });
  own(followTerminalTheme(element, terminal));
  const refreshScrollback = () => {
    const limit = terminalScrollbackLimit(element.dataset.displayMode, fixedDashboardGrid || insideMagnified());
    if (terminal.options.scrollback !== limit) terminal.options.scrollback = limit;
    element.dataset.scrollbackLimit = String(limit);
  };
  own(onTerminalLimitsChange(refreshScrollback));
  terminal.loadAddon(fit);
  terminal.open(element);
  const ticketLinks =
    !scaledPreview && onTicketReference ? registerTerminalTicketLinkProvider(terminal, onTicketReference) : undefined;
  if (ticketLinks)
    own(() => {
      ticketLinks.dispose();
    });
  let webgl: WebglAddon | undefined;
  const mobile80xM = () =>
    !insideMagnified() &&
    terminalUsesMobile80xM(
      isMobileViewport(window.innerWidth),
      fixedDashboardGrid || element.dataset.mobileGridPolicy === '80xm' || insideMagnified(),
      scaledPreview,
      settledResize && insideDrawer(),
    );
  const loadWebgl = () => {
    if (
      element.closest('[data-component="terminal-tile"]') !== null ||
      !element.classList.contains('terminal-viewport--dedicated') ||
      mobile80xM() ||
      !terminalShouldUseWebgl(navigator.userAgent)
    ) {
      element.dataset.renderer = 'dom';
      return;
    }
    try {
      const addon = new WebglAddon();
      terminal.loadAddon(addon);
      webgl = addon;
      element.dataset.renderer = 'webgl';
      addon.onContextLoss(() => {
        if (webgl !== addon) return;
        addon.dispose();
        webgl = undefined;
        element.dataset.renderer = 'dom';
      });
    } catch {
      element.dataset.renderer = 'dom';
    }
  };
  const releaseWebgl = () => {
    if (!webgl) return false;
    const addon = webgl;
    webgl = undefined;
    addon.dispose();
    element.dataset.renderer = 'dom';
    return true;
  };
  let socket: WebSocket | undefined,
    disposeInbound: (() => void) | undefined,
    reconnect: number | undefined,
    heartbeat: number | undefined,
    fitFrame: number | undefined,
    dashboardFrame: number | undefined,
    resumeFrame: number | undefined,
    attempt = 0,
    visible = false,
    disposed = false,
    // The server closed the socket because the terminal ended (HS2-QWT94V): keep the output shown and
    // never reattach.
    ended = false,
    mountFocusAllowed = autoFocus && element.dataset.parked !== 'true',
    focusRequested = mountFocusAllowed,
    initialReplay = true,
    connectedOnce = false,
    replacementReplayPending = false,
    // The output-stream position this emulator has applied, when the server reports one (HS2-K93QHA).
    streamPosition: TerminalStreamPosition | undefined,
    // The emulator shows only a replay's tail until the whole replay that follows it.
    tailShown = false,
    parked = element.dataset.parked === 'true',
    webglParked = parked,
    livenessSupported = false,
    lastInboundAt = 0,
    pingSeq = 0,
    // While set, typed input is held behind an immediate liveness probe (HS2-J52ZJ7).
    inputProbe: number | undefined,
    // Keystrokes typed while the socket is closed or still reopening, sent once it opens so a
    // reconnect never drops what the user typed (HS2-A1R38J). Bounded like a paste.
    pendingInput = '',
    serverSize: { cols: number; rows: number } | undefined,
    // The viewer the last size frame named as the PTY's driver; while it is another viewer this
    // emulator mirrors the PTY grid (HS2-MYFVBA).
    serverDriver: string | null | undefined,
    // Shown inside a grid tile rather than the drawer: fitted to the tile while sharing its socket.
    tiled = false,
    magnifiedPresentation = insideMagnified(),
    tileGridSize: { cols: number; rows: number } | undefined,
    tileCanClaim = false,
    tileWebglReleased = false,
    // Whether this viewer forwards the emulator's replies to the program's queries: the server names
    // one answerer per terminal in each size frame (HS2-0GZZHV). Answering until told otherwise
    // keeps a lone viewer from ever leaving a query unanswered.
    answeringQueries = true,
    // Replayed chunks xterm has not finished parsing; a reply emitted meanwhile answers a past query.
    replayParses = 0,
    // Whether the server named a ConPTY backend; unknown until its first size frame (HS2-8QY2ZX).
    conptyBackend: boolean | undefined,
    // Set while a user gesture that mounted this viewport may still claim PTY sizing (HS2-1YX5VS). A
    // scaled preview is never opened by that gesture: a phone's Workspace Grid card mounts under the
    // click that opened the grid, and like a drawer tile it spends no mount gesture (HS2-5APRKK).
    gestureClaim = scaledPreview
      ? undefined
      : terminalGestureClaimAtMount(typeof navigator === 'undefined' ? undefined : navigator, Date.now());
  if (parked) element.dataset.renderer = 'dom';
  else loadWebgl();
  own(() => {
    disposed = true;
    disposeInbound?.();
    if (reconnect !== undefined) window.clearTimeout(reconnect);
    if (heartbeat !== undefined) window.clearInterval(heartbeat);
    if (inputProbe !== undefined) window.clearTimeout(inputProbe);
    if (fitFrame !== undefined) window.cancelAnimationFrame(fitFrame);
    if (dashboardFrame !== undefined) window.cancelAnimationFrame(dashboardFrame);
    if (resumeFrame !== undefined) window.cancelAnimationFrame(resumeFrame);
    socket?.close();
  });
  const claimsSizing = () => terminalViewportClaimsSizing(scaledPreview, fixedDashboardGrid);
  // HS2-MYFVBA: while another viewer is the active one, this emulator shows the PTY's grid (scaled
  // to fit, never enlarged) and keeps measuring its own fit for the claim that makes it active.
  // Grid tiles and previews already mirror through their own paths.
  const mirroring = () =>
    !tiled && !scaledPreview && serverSize !== undefined && terminalMirrorsPty(viewerId, serverDriver);
  // xterm calls a write's callback right after parsing that chunk, before the next one, so every
  // reply the chunk's queries produce lands while the count is raised (HS2-0GZZHV).
  const replayParseStarted = () => {
    replayParses += 1;
    return () => {
      replayParses -= 1;
    };
  };
  // Every inbound write goes through one ordered writer: a replay split at ConPTY resize repaints
  // holds live output until its last segment is parsed (HS2-8QY2ZX).
  const inboundWriter = createOrderedTerminalWriter(terminal, (repaint) => {
    // HS2-MYFVBA: a replayed ConPTY repaint is drawn in absolute rows of the PTY grid of its moment.
    // A viewer that is not the active one takes that grid first, as it would have live, so a
    // reconnect after the active viewer changed cannot scroll the repaint's top rows away.
    if (!tiled && !scaledPreview && serverDriver !== viewerId)
      resizeTerminalPreservingScroll(terminal, repaint.cols, repaint.rows);
    const buffer = terminal.buffer.active;
    return buffer.type === 'normal' ? conptyRepaintAlignment(repaint, buffer.cursorY, terminal.rows) : '';
  });
  // On a phone-width viewport a dedicated drawer terminal keeps a fixed column count (80 by default,
  // down to 40 for larger text — HS2-WMN626) but fills the available height with M rows, scaled to
  // fit width (HS2-S708S3).
  const mobileCols = () => normalizeMobileTerminalColumns(mobileColumns?.() ?? DEFAULT_MOBILE_TERMINAL_COLUMNS);
  let mobileGridRows = TERMINAL_DASHBOARD_ROWS,
    lastMobileClaimGrid = '',
    lastSettledGeometry: { cols: number; rows: number } | undefined;
  // The fixed local grid: the dashboard's 80×24, or a mirroring preview's last reported PTY size.
  const fixedGridSize = () =>
    mirrorPtyGrid && serverSize ? serverSize : { cols: TERMINAL_DASHBOARD_COLS, rows: TERMINAL_DASHBOARD_ROWS };
  const proposed = () => {
    if (tiled) return tileGridSize ?? serverSize ?? { cols: terminal.cols, rows: terminal.rows };
    if (mobile80xM()) return { cols: mobileCols(), rows: mobileGridRows };
    if (fixedPresentation()) return fixedGridSize();
    const dimensions = fit.proposeDimensions() ?? { cols: terminal.cols, rows: terminal.rows };
    return settledResize ? terminalDedicatedGridSize(dimensions.cols, dimensions.rows) : dimensions;
  };
  const claimDimensions = () =>
    !tiled && !fixedPresentation() && !mobile80xM() && lastSettledGeometry ? lastSettledGeometry : proposed();
  const reconcileScale = () => {
    if (!terminal.element || tiled) return;
    const previewScale = scaledPreview ? applyScaledPreviewTransform(element) : 1;
    if (fixedPresentation() || mobile80xM()) {
      if (!scaledPreview) element.style.transform = '';
      if (!mobile80xM()) element.dataset.scale = String(previewScale);
      delete element.dataset.viewingLabel;
      element.removeAttribute('aria-description');
      return;
    }
    if (!serverSize) return;
    const mirrored = mirroring(),
      authoritative = !mirrored && (claimsSizing() || element.dataset.driving === 'true'),
      // A mirror scales the PTY grid into the cells its own fit would show (HS2-MYFVBA).
      size = mirrored ? claimDimensions() : proposed(),
      scale = authoritative ? 1 : terminalViewportScale(size.cols, size.rows, serverSize.cols, serverSize.rows),
      mismatch = scale < 1;
    terminal.element.style.transformOrigin = mismatch ? 'top left' : '';
    terminal.element.style.transform = mismatch ? `scale(${scale})` : '';
    terminal.element.style.width = mismatch ? `${100 / scale}%` : '';
    terminal.element.style.height = mismatch ? `${100 / scale}%` : '';
    element.dataset.scale = String(scale);
    delete element.dataset.viewingLabel;
    element.removeAttribute('aria-description');
  };
  // A heartbeat/geometry claim (interacting:false): keeps the lease alive and reports size, but
  // must NOT advance the arbiter's recency, so one device's heartbeats can't steal size control
  // from the device the user last touched (HS2-3ZBQDG).
  const claim = () => {
    // The visible tile owns this viewport while the drawer is hidden. It claims the 80×24 grid
    // through the same arbiter as a dedicated terminal and scales it to the card (HS2-JQCGQF).
    const sizingFocus = claimsSizing() && (!tiled || tileCanClaim),
      claimVisible = visible && (!tiled || tileCanClaim);
    element.dataset.sizingFocus = String(sizingFocus);
    element.dataset.viewportVisible = String(claimVisible);
    if (socket?.readyState !== WebSocket.OPEN) return;
    if (!fixedPresentation() && !mobile80xM() && element.dataset.geometryReady !== 'true') return;
    const size = claimDimensions(),
      // A viewport the user just opened (a tap or click that mounted it) takes PTY sizing with its first
      // eligible claim; a passive mount, a reconnect, or a later claim does not (HS2-1YX5VS). An inert
      // grid tile is never interacted with, so its 80×24 claim stays passive (HS2-JQCGQF).
      interacting = !tiled && terminalGestureClaimDue(gestureClaim, Date.now(), sizingFocus && claimVisible);
    if (interacting) gestureClaim = undefined;
    socket.send(
      terminalResizeClaim(viewerId, size.cols, size.rows, sizingFocus, claimVisible, interacting, !scaledPreview),
    );
  };
  // A genuine user interaction (tap/click/focus/keystroke) on THIS device: an interacting claim
  // makes this the "last interacted" viewport, so it takes over PTY sizing (HS2-3ZBQDG).
  // An interaction that lands before the socket opens, the first geometry pass settles, or the
  // viewport is reported visible (opening a magnified Workspace Grid terminal focuses it at once) is
  // deferred, not dropped or sent as an invisible claim the arbiter ignores: the settled pass or the
  // visibility report sends it, so this viewport takes over PTY sizing at its fitted grid (HS2-6179FV).
  let lastInteractionAt = 0,
    pendingInteraction = false;
  const signalInteraction = () => {
    if (scaledPreview || tiled) return;
    if (
      socket?.readyState !== WebSocket.OPEN ||
      !visible ||
      (!fixedPresentation() && !mobile80xM() && element.dataset.geometryReady !== 'true')
    ) {
      pendingInteraction = true;
      return;
    }
    pendingInteraction = false;
    const sizingFocus = claimsSizing();
    element.dataset.sizingFocus = String(sizingFocus);
    element.dataset.viewportVisible = String(visible);
    const size = claimDimensions();
    socket.send(terminalResizeClaim(viewerId, size.cols, size.rows, sizingFocus, visible, true, !scaledPreview));
    lastInteractionAt = Date.now();
    gestureClaim = undefined;
  };
  // Typing fires per keystroke; throttle the interacting claim so steady typing doesn't flood the
  // socket while still keeping this device's recency fresh within the focus-hold (HS2-MYFVBA).
  const signalInteractionThrottled = () => {
    if (Date.now() - lastInteractionAt >= TERMINAL_INTERACTION_CLAIM_INTERVAL_MS) signalInteraction();
  };
  const applyDashboardPhysicalFill = () => {
    const screen = terminal.element?.querySelector<HTMLElement>('.xterm-screen');
    if (!terminal.element || !screen || screen.offsetWidth <= 0 || screen.offsetHeight <= 0) return;
    const style = getComputedStyle(element),
      horizontalPadding = parseFloat(style.paddingLeft) + parseFloat(style.paddingRight),
      verticalPadding = parseFloat(style.paddingTop) + parseFloat(style.paddingBottom),
      targetWidth = Math.max(1, element.clientWidth - horizontalPadding - 1),
      targetHeight = Math.max(1, element.clientHeight - verticalPadding - 1);
    if (mobile80xM() && mirroring() && serverSize) {
      // HS2-MYFVBA: another viewer is active, so the phone shows the PTY's grid scaled to fit its
      // width and height, and keeps the 80×M rows it would claim once it becomes active.
      if (terminal.cols !== serverSize.cols || terminal.rows !== serverSize.rows) {
        resizeTerminalPreservingScroll(terminal, serverSize.cols, serverSize.rows);
        return;
      }
      const scale = Math.min(1, targetWidth / screen.offsetWidth, targetHeight / screen.offsetHeight);
      if (!(scale > 0)) return;
      const cols = mobileCols();
      mobileGridRows = terminalMobileOwnRows(
        cols,
        screen.offsetWidth / Math.max(1, terminal.cols),
        screen.offsetHeight / Math.max(1, terminal.rows),
        targetWidth,
        targetHeight,
      );
      terminal.element.style.transformOrigin = 'top left';
      terminal.element.style.transform = `scale(${scale})`;
      terminal.element.style.width = terminalInverseScalePercent(scale);
      terminal.element.style.height = terminalInverseScalePercent(scale);
      element.dataset.scale = String(scale);
      element.dataset.physicalScale = String(scale);
      element.dataset.gridSize = `${terminal.cols}x${terminal.rows}`;
      element.dataset.geometryReady = 'true';
      if (autoFocus && focusRequested) terminal.focus();
      const grid = `${cols}x${mobileGridRows}`;
      if (lastMobileClaimGrid !== grid) {
        lastMobileClaimGrid = grid;
        claim();
      }
      return;
    }
    if (mobile80xM()) {
      // The mobile column count is fixed and scaled to fit the phone width; M rows chosen to fill the available
      // height at that scale (HS2-Z84F78). Resizing reflows the measured screen, so a cols/rows
      // change returns early and the next render re-measures before applying the transform.
      const cols = mobileCols();
      if (terminal.cols !== cols) {
        terminal.resize(cols, terminal.rows);
        return;
      }
      const scale = targetWidth / screen.offsetWidth;
      if (scale <= 0) return;
      const rowHeight = screen.offsetHeight / Math.max(1, terminal.rows),
        rows = Math.max(1, Math.floor(targetHeight / (scale * rowHeight)));
      if (rows !== terminal.rows) {
        mobileGridRows = rows;
        terminal.resize(cols, rows);
        element.dataset.gridSize = `${cols}x${rows}`;
        return;
      }
      mobileGridRows = rows;
      terminal.element.style.transformOrigin = 'top left';
      terminal.element.style.transform = `scale(${scale})`;
      // CSS transforms change paint geometry, not layout geometry. Give xterm's root the inverse
      // layout size so its viewport and vertical scrollbar still reach the visible right edge.
      terminal.element.style.width = terminalInverseScalePercent(scale);
      terminal.element.style.height = terminalInverseScalePercent(scale);
      element.dataset.scale = String(scale);
      element.dataset.physicalScale = String(scale);
      element.dataset.gridSize = `${cols}x${rows}`;
      element.dataset.geometryReady = 'true';
      if (autoFocus && focusRequested) terminal.focus();
      const grid = `${cols}x${rows}`;
      if (lastMobileClaimGrid !== grid) {
        lastMobileClaimGrid = grid;
        claim();
      }
      return;
    }
    const scale = terminalPhysicalScale(screen.offsetWidth, screen.offsetHeight, targetWidth, targetHeight);
    if (scale <= 0) return;
    // Keep pointer hit-testing, text selection, and link ranges aligned with glyphs for any
    // interactive fixed grid. xterm measures mouse cells before CSS transforms, so fit its font.
    if (fixedPresentation() && !scaledPreview) {
      const current = terminal.options.fontSize ?? TERMINAL_DASHBOARD_FONT_SIZE,
        naturalScale = terminalPhysicalScale(
          TERMINAL_PREVIEW_NATURAL_WIDTH,
          TERMINAL_PREVIEW_NATURAL_HEIGHT,
          targetWidth,
          targetHeight,
        ),
        next = Math.min(
          TERMINAL_DASHBOARD_FONT_SIZE,
          terminalFittedFontSize(TERMINAL_DASHBOARD_FONT_SIZE, naturalScale),
        );
      if (Math.abs(next - current) > 0.25) {
        terminal.options.fontSize = next;
        element.dataset.fontSize = String(next);
        element.dataset.geometryReady = 'false';
        terminal.element.style.transform = '';
        return;
      }
      terminal.element.style.transformOrigin = 'top left';
      terminal.element.style.transform = `scale(${scale})`;
      element.dataset.physicalScale = String(scale);
    } else {
      // A mirroring preview anchors its grid top-left on the canvas, like the terminal it mirrors.
      terminal.element.style.transformOrigin = mirrorPtyGrid ? 'top left' : '';
      terminal.element.style.transform = `scale(${scale})`;
      if (mirrorPtyGrid) {
        publishPreviewGrid(element, screen, scale);
        applyScaledPreviewTransform(element);
      }
      element.dataset.physicalScale = String(scale);
    }
    terminal.element.style.width = '';
    terminal.element.style.height = '';
    element.dataset.geometryReady = 'true';
    if (focusRequested && (autoFocus || insideMagnified()) && automaticInputFocusAllowed(window.innerWidth)) {
      terminal.focus();
      focusRequested = false;
      claim();
    }
  };
  const scheduleDashboardFill = () => {
    if ((!fixedPresentation() && !mobile80xM()) || dashboardFrame !== undefined) return;
    dashboardFrame = window.requestAnimationFrame(() => {
      dashboardFrame = undefined;
      applyDashboardPhysicalFill();
    });
  };
  // A tiled emulator scales its 80×24 screen (or a mirrored PTY grid) into its frame and centers it.
  const layoutTile = () => {
    if (!tiled || disposed || !terminal.element) return;
    if (
      serverSize &&
      (!tileCanClaim || element.dataset.driving === 'false') &&
      (terminal.cols !== serverSize.cols || terminal.rows !== serverSize.rows)
    )
      resizeTerminalPreservingScroll(terminal, serverSize.cols, serverSize.rows);
    const screen = terminal.element.querySelector<HTMLElement>('.xterm-screen'),
      frame = element.parentElement;
    if (!screen || !frame) return;
    const layout = terminalTileLayout(screen.offsetWidth, screen.offsetHeight, frame.clientWidth, frame.clientHeight);
    if (!layout) return;
    element.style.width = `${screen.offsetWidth}px`;
    element.style.height = `${screen.offsetHeight}px`;
    element.style.transform = `translate(${layout.x}px, ${layout.y}px) scale(${layout.scale})`;
    element.dataset.tileScale = String(layout.scale);
    element.dataset.gridSize = `${terminal.cols}x${terminal.rows}`;
  };
  let tileFrame: number | undefined;
  const scheduleTileLayout = () => {
    if (tileFrame !== undefined) return;
    tileFrame = window.requestAnimationFrame(() => {
      tileFrame = undefined;
      layoutTile();
    });
  };
  own(() => {
    if (tileFrame !== undefined) window.cancelAnimationFrame(tileFrame);
  });
  const render = terminal.onRender(() => {
    if (tiled) scheduleTileLayout();
    else scheduleDashboardFill();
  });
  own(() => {
    render.dispose();
  });
  const applySettledGeometry = () => {
    if (disposed || parked || element.closest('[hidden]')) return;
    if (tiled) {
      const frame = element.parentElement;
      if (!frame || !frame.clientWidth || !frame.clientHeight) return;
      // Every grid tile shows the same 80×24 PTY as its fixed dashboard preview, at the
      // dashboard font, and scales that grid into the card instead of shrinking the PTY to
      // the card's cell count (HS2-JQCGQF).
      const sizing = terminalTileSizing();
      tileCanClaim = sizing.canClaim;
      tileGridSize = sizing.grid;
      resizeTerminalPreservingScroll(terminal, tileGridSize.cols, tileGridSize.rows);
      element.dataset.geometryReady = 'true';
      layoutTile();
      claim();
      return;
    }
    const mirrored = mirroring();
    element.dataset.mirroring = String(mirrored);
    try {
      if (mobile80xM()) {
        releaseWebgl();
        const size = terminalDisplayGrid({ cols: mobileCols(), rows: mobileGridRows }, serverSize, mirrored);
        terminal.resize(size.cols, size.rows);
        scheduleDashboardFill();
      } else if (fixedPresentation()) {
        const size = terminalDisplayGrid(fixedGridSize(), serverSize, mirrored);
        terminal.resize(size.cols, size.rows);
        scheduleDashboardFill();
      } else if (mirrored && serverSize) {
        // Measure this viewport's own fit for its next claim, but keep the emulator at the PTY grid.
        if (element.clientWidth === 0 || element.clientHeight === 0) return;
        const proposal = fit.proposeDimensions();
        if (!proposal || !(proposal.cols > 0) || !(proposal.rows > 0)) return;
        lastSettledGeometry = settledResize ? terminalDedicatedGridSize(proposal.cols, proposal.rows) : proposal;
        resizeTerminalPreservingScroll(terminal, serverSize.cols, serverSize.rows);
        element.dataset.geometryReady = 'true';
        if (focusRequested && insideMagnified()) terminal.focus();
      } else {
        // HS2-RF6YQW: an element with no layout size (hidden for a moment while its socket
        // reconnects) is not a geometry. Fitting it proposed a degenerate grid (11×7); the reflow
        // to it left xterm's viewport scrolled above the bottom, so later output stopped
        // following. Keep the current grid; the ResizeObserver fits again once it is laid out.
        if (element.clientWidth === 0 || element.clientHeight === 0) return;
        fit.fit();
        if (settledResize) {
          const contained = terminalDedicatedGridSize(terminal.cols, terminal.rows);
          terminal.resize(contained.cols, contained.rows);
          element.dataset.containmentRows = '1';
        }
        element.dataset.geometryReady = 'true';
        // A focus requested while the unfitted terminal was still hidden could not land; retry it now.
        if (focusRequested && insideMagnified()) terminal.focus();
      }
    } catch {
      /* layout can be transiently zero-sized */
      return;
    }
    if (!fixedPresentation() && !mobile80xM() && !mirrored)
      lastSettledGeometry = { cols: terminal.cols, rows: terminal.rows };
    element.dataset.gridSize = `${terminal.cols}x${terminal.rows}`;
    reconcileScale();
    // The settled grid always reaches the arbiter: a deferred interaction that still cannot be sent
    // (the viewport is not yet reported visible) must not swallow the geometry claim, or the PTY keeps
    // another viewport's size and a bottom-drawer terminal under-fills its frame (HS2-KRQRWH).
    const deferred = pendingInteraction;
    if (deferred) signalInteraction();
    if (!deferred || pendingInteraction) claim();
  };
  // A rail drag that skipped a layout change owes this terminal one fit when it ends (HS2-85Y420).
  let railResizeHeld = false;
  // One geometry pass per frame of layout change. The ResizeObserver reports every later size
  // change, so no delayed re-settle is needed; a second pass only re-resized the PTY and made
  // TUIs redraw after mount (HS2-GSRZX6).
  const fitAndClaim = () => {
    if (fitFrame !== undefined) window.cancelAnimationFrame(fitFrame);
    const hold = terminalResizeHold(
      (window as unknown as { document?: Document }).document?.body.dataset.resizingRegion,
      insideDrawer(),
    );
    if (hold === 'rail') railResizeHeld = true;
    if (hold) return;
    fitFrame = window.requestAnimationFrame(() => {
      fitFrame = undefined;
      applySettledGeometry();
    });
  };
  const finishDrawerResize = () => {
    if (!insideDrawer()) return;
    if (settledResize && automaticInputFocusAllowed(window.innerWidth)) terminal.focus();
    applySettledGeometry();
  };
  window.addEventListener(TERMINAL_DRAWER_RESIZE_END_EVENT, finishDrawerResize);
  own(() => {
    window.removeEventListener(TERMINAL_DRAWER_RESIZE_END_EVENT, finishDrawerResize);
  });
  const finishRailResize = () => {
    if (!railResizeHeld) return;
    railResizeHeld = false;
    applySettledGeometry();
  };
  window.addEventListener(TERMINAL_RAIL_RESIZE_END_EVENT, finishRailResize);
  own(() => {
    window.removeEventListener(TERMINAL_RAIL_RESIZE_END_EVENT, finishRailResize);
  });
  const refitMobileColumns = () => {
    if (mobile80xM()) applySettledGeometry();
  };
  window.addEventListener(MOBILE_TERMINAL_COLUMNS_CHANGE_EVENT, refitMobileColumns);
  own(() => {
    window.removeEventListener(MOBILE_TERMINAL_COLUMNS_CHANGE_EVENT, refitMobileColumns);
  });
  // A closed socket only reconnected on its own backoff timer (up to 8 s), and keystrokes typed
  // meanwhile were dropped silently, so a drawer terminal whose socket died (server restart, sleep,
  // a LAN drop) read as locked up until a page reload (HS2-KRQRWH). Any sign that the user is back
  // (typing, a pointer, focus, the page becoming visible, the network returning) reconnects at once.
  // An OPEN socket that stopped answering liveness probes is as dead as a CLOSED one, but
  // `close()` on a half-open connection can sit in CLOSING for minutes: abandon it and attach a
  // fresh socket instead of waiting for its close event (HS2-51HQ3S).
  const socketStale = () =>
    socket?.readyState === WebSocket.OPEN && terminalSocketStale({ livenessSupported, lastInboundAt, now: Date.now() });
  // Held input stays in `pendingInput`, so the next socket replays it once it opens.
  const endInputProbe = () => {
    if (inputProbe !== undefined) window.clearTimeout(inputProbe);
    inputProbe = undefined;
    delete element.dataset.inputHeld;
  };
  const abandonSocket = (connection: 'reconnecting' | 'parked' = 'reconnecting') => {
    const dead = socket;
    socket = undefined;
    disposeInbound?.();
    disposeInbound = undefined;
    if (heartbeat !== undefined) window.clearInterval(heartbeat);
    heartbeat = undefined;
    endInputProbe();
    element.dataset.connection = connection;
    try {
      dead?.close();
    } catch {
      // Already closing: its late events are ignored because it is no longer `socket`.
    }
  };
  const reconnectNow = () => {
    if (scaledPreview) return;
    reconnectAttached();
  };
  // Activity never reconnects a read-only preview, but its owner's explicit resume does: a dashboard
  // tile scrolled back into view reattaches from its applied position (HS2-3Z0TNH).
  const reconnectAttached = () => {
    if (disposed || ended || parked) return;
    if (socketStale()) abandonSocket();
    if (socket && socket.readyState !== WebSocket.CLOSED) return;
    if (reconnect !== undefined) window.clearTimeout(reconnect);
    reconnect = undefined;
    attempt = 0;
    connect();
  };
  const connect = () => {
    if (disposed || ended || parked || (socket && socket.readyState !== WebSocket.CLOSED)) return;
    reconnect = undefined;
    initialReplay = true;
    livenessSupported = false;
    element.dataset.connection = 'connecting';
    const current = new WebSocket(
      terminalAttachUrl(url, {
        maxBytes: terminalReplayMaxBytes(terminal.options.scrollback ?? 0, terminal.rows),
        compression: terminalReplayCompressionSupported(),
        // A provisional tail carries the snapshot's end offset before the emulator has the whole
        // snapshot. Reattach requests the head too if parking interrupted that replacement.
        ...(connectedOnce && !tailShown && streamPosition !== undefined ? { resumeFrom: streamPosition } : {}),
        // Across a real network a large replay paints its tail first (HS2-K93QHA).
        ...(progressiveReplay ? { tailBytes: TERMINAL_REPLAY_TAIL_BYTES } : {}),
      }),
    );
    socket = current;
    current.binaryType = 'arraybuffer';
    // Frames apply in server order, including behind an asynchronously decoded replay (HS2-K93QHA).
    const inbound = createTerminalInboundSequencer(
      (frame) => {
        if (socket === current) handleInbound(frame);
      },
      () => {
        if (socket !== current) return;
        abandonSocket();
        reconnectNow();
      },
    );
    disposeInbound = () => {
      inbound.dispose();
    };
    current.addEventListener('open', () => {
      if (socket !== current) return;
      // Every attach begins with the broker/server's authoritative scrollback snapshot. Defer
      // replacement until that binary frame arrives so reset + replay enter xterm as one parser
      // write; clearing synchronously here exposes a blank frame while the replay is in flight.
      replacementReplayPending = connectedOnce;
      connectedOnce = true;
      attempt = 0;
      element.dataset.connection = 'connected';
      fitAndClaim();
      // The keys that produced buffered input already signalled their interaction (HS2-1YX5VS).
      if (pendingInput) {
        current.send(pendingInput);
        pendingInput = '';
      }
      if (mountFocusAllowed) terminal.focus();
      lastInboundAt = Date.now();
      heartbeat = window.setInterval(() => {
        if (socketStale()) {
          abandonSocket();
          reconnectNow();
          return;
        }
        claim();
        if (livenessSupported && socket?.readyState === WebSocket.OPEN) socket.send(terminalPing(++pingSeq));
      }, TERMINAL_PING_INTERVAL_MS);
    });
    current.addEventListener('message', (event) => {
      if (socket !== current) return;
      lastInboundAt = Date.now();
      // Any frame proves the socket is alive: release input held behind a probe (HS2-J52ZJ7).
      if (inputProbe !== undefined) {
        endInputProbe();
        if (pendingInput) {
          current.send(pendingInput);
          pendingInput = '';
        }
      }
      inbound.push(event.data);
    });
    const handleInbound = (frame: TerminalInbound) => {
      if (frame.type === 'text') {
        const liveness = terminalLivenessFrame(frame.value);
        if (liveness === 'hello') livenessSupported = true;
        if (liveness) return;
        if (isTerminalReplacementReplay(frame.value)) {
          replacementReplayPending = true;
          initialReplay = true;
          return;
        }
        const size = parseTerminalSizeMessage(frame.value);
        if (!size) return;
        serverSize = size.pty_size;
        conptyBackend = size.pty_backend === 'conpty';
        // Before the resize below, so a ConPTY terminal grows its rows the way ConPTY repaints.
        const windowsPty = terminalWindowsPty(size);
        if (windowsPty && terminal.options.windowsPty?.backend !== windowsPty.backend)
          terminal.options.windowsPty = windowsPty;
        const drivenByViewer = size.driven_by === viewerId;
        serverDriver = size.driven_by;
        const local = terminalDisplayGrid(claimDimensions(), serverSize, mirroring());
        resizeTerminalPreservingScroll(terminal, local.cols, local.rows);
        element.dataset.mirroring = String(mirroring());
        element.dataset.driving = String(drivenByViewer);
        answeringQueries = terminalAnswersQueries(viewerId, size);
        element.dataset.answersQueries = String(answeringQueries);
        element.dataset.ptySize = `${size.pty_size.cols}x${size.pty_size.rows}`;
        element.dataset.gridSize = `${terminal.cols}x${terminal.rows}`;
        queueMicrotask(tiled ? layoutTile : reconcileScale);
        return;
      }
      streamPosition = nextTerminalStreamPosition(streamPosition, frame);
      // An announced replacement resets the emulator like the legacy replace control; a resume
      // appends exactly the output this viewer missed.
      if (frame.header?.kind === 'replace') {
        replacementReplayPending = true;
        initialReplay = true;
      }
      if (frame.header?.kind === 'resume') {
        replacementReplayPending = false;
        initialReplay = false;
      }
      // The whole replay that follows a tail keeps a reader's place: a user who scrolled up into
      // the tail stays the same distance from the bottom (HS2-K93QHA).
      const keepFromBottom =
        frame.header?.kind === 'replace' && tailShown
          ? terminal.buffer.active.baseY - terminal.buffer.active.viewportY
          : 0;
      tailShown = frame.header?.kind === 'tail';
      let bytes = frame.bytes;
      // Replayed output (an attach replay, a tail, a replacement, or the output missed while
      // disconnected) repeats the program's past queries; answering them again would hand the
      // program stale replies, one per attaching viewer (HS2-0GZZHV).
      const replayed = frame.header !== undefined || initialReplay;
      if (initialReplay) {
        initialReplay = false;
        if (fixedPresentation() || tiled) bytes = stripLeadingZshPromptEolMark(bytes);
      }
      if (replacementReplayPending) {
        replacementReplayPending = false;
        bytes = terminalReplacementPayload(bytes);
      }
      const parsed = replayed ? replayParseStarted() : undefined;
      // A replay is parsed at this viewer's size, not ConPTY's: each in-band resize repaint first
      // lines xterm's screen up with ConPTY's (HS2-8QY2ZX). A fresh viewer's first replay precedes
      // its size frame, so only a server that has named a Unix PTY skips the split.
      const segments = replayed && conptyBackend !== false ? splitConptyRepaints(bytes) : [{ bytes }];
      inboundWriter.write(
        segments,
        keepFromBottom <= 0
          ? parsed
          : () => {
              parsed?.();
              terminal.scrollToLine(Math.max(0, terminal.buffer.active.baseY - keepFromBottom));
            },
      );
    };
    const disconnected = (event: Event) => {
      if (socket !== current || disposed) return;
      if (heartbeat !== undefined) window.clearInterval(heartbeat);
      heartbeat = undefined;
      endInputProbe();
      // The terminal ended (HS2-QWT94V): let an already-received final replay finish decoding.
      // A reattach would only replay the exited terminal and close again, in a loop.
      if (terminalSocketEnded(event as CloseEvent)) {
        ended = true;
        pendingInput = '';
        element.dataset.connection = 'ended';
        return;
      }
      socket = undefined;
      inbound.dispose();
      disposeInbound = undefined;
      element.dataset.connection = 'reconnecting';
      const delay = terminalReconnectDelay(attempt++);
      reconnect = window.setTimeout(connect, delay);
    };
    current.addEventListener('close', disconnected);
    current.addEventListener('error', () => {
      current.close();
    });
  };
  // A hidden viewport keeps its emulator and applied output position (HS2-WGTQ6X, HS2-3Z0TNH).
  // Closing its I/O releases the server-side size claim and stops hidden replay and heartbeats.
  const park = () => {
    parked = true;
    mountFocusAllowed = false;
    focusRequested = false;
    gestureClaim = undefined;
    pendingInteraction = false;
    visible = false;
    element.dataset.viewportVisible = 'false';
    if (reconnect !== undefined) window.clearTimeout(reconnect);
    reconnect = undefined;
    if (!ended) abandonSocket('parked');
    if (fitFrame !== undefined) window.cancelAnimationFrame(fitFrame);
    fitFrame = undefined;
    if (resumeFrame !== undefined) window.cancelAnimationFrame(resumeFrame);
    resumeFrame = undefined;
    // Hidden viewports must not hold a WebGL context: browsers cap live contexts per page.
    webglParked = releaseWebgl() || webglParked;
  };
  const resume = (event: Event) => {
    parked = false;
    fitAndClaim();
    if (
      (event as CustomEvent<{ focus?: boolean } | null>).detail?.focus &&
      automaticInputFocusAllowed(window.innerWidth)
    ) {
      focusRequested = true;
      // Reparenting a live tile may retain DOM focus, so `terminal.focus()` need not emit
      // another focusin. The explicit resume intent must claim interaction itself; a missed
      // event otherwise leaves the previous viewer driving the real PTY (HS2-Y35W56).
      signalInteraction();
      terminal.focus();
    } else {
      claim();
    }
    reconnectAttached();
    // HS2-M5QPED: a terminal restored into the drawer joins an open terminal search.
    if (!scaledPreview) element.dispatchEvent(new CustomEvent(TERMINAL_SEARCH_READY_EVENT, { bubbles: true }));
    if (!webglParked) return;
    // Paint the first frame with the DOM renderer, then restore WebGL off the critical path.
    webglParked = false;
    resumeFrame = window.requestAnimationFrame(() => {
      resumeFrame = undefined;
      if (!disposed && !parked && !webgl) loadWebgl();
    });
  };
  element.addEventListener(TERMINAL_VIEWPORT_PARK_EVENT, park);
  element.addEventListener(TERMINAL_VIEWPORT_RESUME_EVENT, resume);
  own(() => {
    element.removeEventListener(TERMINAL_VIEWPORT_PARK_EVENT, park);
    element.removeEventListener(TERMINAL_VIEWPORT_RESUME_EVENT, resume);
  });
  const resize = new ResizeObserver(fitAndClaim);
  own(() => {
    resize.disconnect();
  });
  // The unit harness stubs `window` without a document; a real page always has one.
  const pageDocument: Document | undefined = (window as unknown as { document?: Document }).document;
  const reconnectWhenShown = () => {
    if (pageDocument?.visibilityState === 'hidden') return;
    reconnectNow();
  };
  pageDocument?.addEventListener('visibilitychange', reconnectWhenShown);
  window.addEventListener('pageshow', reconnectWhenShown);
  window.addEventListener('focus', reconnectWhenShown);
  window.addEventListener('online', reconnectWhenShown);
  own(() => {
    pageDocument?.removeEventListener('visibilitychange', reconnectWhenShown);
    window.removeEventListener('pageshow', reconnectWhenShown);
    window.removeEventListener('focus', reconnectWhenShown);
    window.removeEventListener('online', reconnectWhenShown);
  });
  // A scaled preview, and a tiled emulator, fit their frame (the parent); other viewports fit themselves.
  const observedTarget = () => (scaledPreview || tiled ? (element.parentElement ?? element) : element);
  resize.observe(observedTarget());
  fitAndClaim();
  const intersection = new IntersectionObserver((entries) => {
    const next = !parked && (entries[0]?.isIntersecting ?? false);
    if (next !== visible) {
      visible = next;
      // The arbiter only follows a visible viewport, so an interaction waits for visibility too.
      const deferred = visible && pendingInteraction;
      if (deferred) signalInteraction();
      if (!deferred || pendingInteraction) claim();
      // A viewport that comes back into view on a socket its backoff is still waiting to reopen
      // reconnects now (HS2-KRQRWH).
      if (visible) reconnectNow();
    }
  });
  own(() => {
    intersection.disconnect();
  });
  intersection.observe(observedTarget());
  // The owner moved this live viewport into a new frame: keep the emulator, socket, and scrollback,
  // and re-observe the new frame so the next geometry pass fits it (HS2-AMNNBR, HS2-TBQQ00).
  const reparent = () => {
    resize.disconnect();
    intersection.disconnect();
    resize.observe(observedTarget());
    intersection.observe(observedTarget());
    fitAndClaim();
    scheduleDashboardFill();
  };
  element.addEventListener(TERMINAL_VIEWPORT_REPARENT_EVENT, reparent);
  own(() => {
    element.removeEventListener(TERMINAL_VIEWPORT_REPARENT_EVENT, reparent);
  });
  // HS2-7JS89G: xterm 6.0.0 defers a renderer resize while its screen is not intersecting (an
  // instance mid-move between containers), but syncs its viewport scroll area only on the buffer
  // resize, before that deferred resize lands, and never again. The scroll area kept the previous
  // grid's height and capped scrolling above the bottom, so a moved tile showed stale rows and
  // `scrollToBottom` could not move it. Re-sync the viewport after each render; it only rewrites the
  // scroll dimensions from the current renderer, so it is cheap and idempotent. xterm exposes no
  // public sync, hence the guarded internal call. Remove it once xterm re-syncs on renderer
  // dimension changes.
  const xtermViewport = (terminal as unknown as { _core?: { _viewport?: { _sync?: () => void } } })._core?._viewport;
  // A tile is inert, so nobody scrolls it: it always shows the end of the output. After a move xterm
  // can apply the previous container's stale scroll position; once the scroll area is current, the
  // next frame returns the tile to the bottom. Attempts reset on every resize or presentation change,
  // so a scroll area that cannot move yet never turns into a render loop.
  let tileFollowFrame: number | undefined,
    tileFollowAttempts = 0;
  const followTileBottom = () => {
    tileFollowFrame = undefined;
    if (!tiled || disposed) return;
    const buffer = terminal.buffer.active;
    if (buffer.viewportY < buffer.baseY) terminal.scrollToBottom();
  };
  const queueTileFollow = () => {
    if (!tiled || tileFollowFrame !== undefined || tileFollowAttempts >= TILE_FOLLOW_ATTEMPTS) return;
    const buffer = terminal.buffer.active;
    if (buffer.viewportY >= buffer.baseY) return;
    tileFollowAttempts += 1;
    tileFollowFrame = window.requestAnimationFrame(followTileBottom);
  };
  const viewportRender = terminal.onRender(() => {
      xtermViewport?._sync?.();
      queueTileFollow();
    }),
    viewportScroll = terminal.onScroll(queueTileFollow),
    viewportResize = terminal.onResize(() => {
      tileFollowAttempts = 0;
    });
  own(() => {
    viewportRender.dispose();
    viewportScroll.dispose();
    viewportResize.dispose();
    if (tileFollowFrame !== undefined) window.cancelAnimationFrame(tileFollowFrame);
  });
  // One emulator per terminal (HS2-EYD24K): the owner moves this dedicated viewport into a grid tile and
  // back. In a tile the emulator keeps its socket and scrollback, and scales an 80×24 grid to the frame.
  const tileStyles = ['inset', 'width', 'height', 'overflow', 'transform', 'transformOrigin'] as const;
  const present = (event: Event) => {
    // A new presentation is a new chance for an inert tile to reach the bottom (HS2-7JS89G).
    tileFollowAttempts = 0;
    const tile = Boolean((event as CustomEvent<TerminalViewportPresentationDetail | null>).detail?.tile);
    const changed = tile !== tiled;
    const wasParked = parked;
    parked = false;
    if (magnifiedPresentation && !insideMagnified() && !fixedGrid) {
      terminal.options.fontSize = 12;
      delete element.dataset.fontSize;
    }
    if (!magnifiedPresentation && insideMagnified()) {
      element.dataset.geometryReady = 'false';
      focusRequested = automaticInputFocusAllowed(window.innerWidth);
    }
    magnifiedPresentation = insideMagnified();
    if (changed) {
      tiled = tile;
      if (tile) {
        tileGridSize = undefined;
        tileCanClaim = false;
        // Opening a grid is not opening this terminal: a tile spends no mount gesture (HS2-JQCGQF).
        gestureClaim = undefined;
        element.dataset.geometryReady = 'false';
        if (fitFrame !== undefined) window.cancelAnimationFrame(fitFrame);
        fitFrame = undefined;
        // A tile never holds a WebGL context: grids can show more terminals than browsers allow.
        tileWebglReleased = releaseWebgl() || tileWebglReleased;
        terminal.options.disableStdin = true;
        terminal.options.cursorBlink = false;
        terminal.blur();
        terminal.scrollToBottom();
        // Drop the drawer's own fit transform (the phone 80xM scale); the tile scales the whole viewport.
        if (terminal.element) {
          terminal.element.style.transform = '';
          terminal.element.style.width = '';
          terminal.element.style.height = '';
        }
        element.inert = true;
        element.setAttribute('aria-hidden', 'true');
        element.dataset.presentation = 'tile';
        element.style.inset = '0 auto auto 0';
        element.style.overflow = 'hidden';
        element.style.transformOrigin = 'top left';
        // The tile renders the 80×24 grid at the dashboard preview's font and line height, so
        // its natural screen has the preview's proportions and fills the card (HS2-JQCGQF).
        terminal.options.fontSize = TERMINAL_DASHBOARD_FONT_SIZE;
        terminal.options.lineHeight = TERMINAL_DASHBOARD_LINE_HEIGHT;
        element.dataset.fontSize = String(TERMINAL_DASHBOARD_FONT_SIZE);
        element.dataset.letterSpacing = '0';
        element.dataset.lineHeight = String(TERMINAL_DASHBOARD_LINE_HEIGHT);
        delete element.dataset.containmentRows;
      } else {
        tileGridSize = undefined;
        tileCanClaim = false;
        // Restore the drawer's own font; the next geometry pass refits the drawer grid (or the
        // magnified pass fits its font) and claims that size (HS2-JQCGQF).
        terminal.options.fontSize = initialFixedGrid ? TERMINAL_DASHBOARD_FONT_SIZE : 12;
        terminal.options.lineHeight = initialFixedGrid ? TERMINAL_DASHBOARD_LINE_HEIGHT : 1;
        if (!initialFixedGrid) {
          delete element.dataset.fontSize;
          delete element.dataset.letterSpacing;
          delete element.dataset.lineHeight;
        }
        for (const property of tileStyles) element.style[property] = '';
        element.inert = false;
        element.removeAttribute('aria-hidden');
        delete element.dataset.presentation;
        delete element.dataset.tileScale;
        terminal.options.disableStdin = false;
        terminal.options.cursorBlink = true;
      }
    }
    if (!tile && insideMagnified()) tileWebglReleased = releaseWebgl() || tileWebglReleased;
    if (!tile && !insideMagnified() && (tileWebglReleased || initialTilePresentation)) {
      tileWebglReleased = false;
      resumeFrame = window.requestAnimationFrame(() => {
        resumeFrame = undefined;
        if (!disposed && !parked && !tiled && !webgl) loadWebgl();
      });
    }
    reparent();
    refreshScrollback();
    claim();
    if (tile && wasParked) reconnectNow();
  };
  element.addEventListener(TERMINAL_VIEWPORT_PRESENTATION_EVENT, present);
  own(() => {
    element.removeEventListener(TERMINAL_VIEWPORT_PRESENTATION_EVENT, present);
  });
  if (initialTilePresentation)
    present(
      new CustomEvent<TerminalViewportPresentationDetail>(TERMINAL_VIEWPORT_PRESENTATION_EVENT, {
        detail: { tile: true },
      }),
    );
  else if (element.inert) {
    // HS2-E2YQMF: a grid creates a terminal's dedicated viewport already inert and hidden
    // (`createDedicatedTerminalTileViewport`). When its tile runtime is disposed and the same element
    // is later mounted interactively, no tile-to-interactive transition runs, so nothing cleared that
    // state and the drawer showed a terminal that could not be focused or typed into.
    element.inert = false;
    element.removeAttribute('aria-hidden');
  }
  const focus = () => {
      if (fixedDashboardGrid && element.dataset.geometryReady !== 'true') return;
      focusRequested = false;
      if (fixedDashboardGrid) claim();
      else applySettledGeometry();
    },
    focusTerminal = () => {
      terminal.focus();
    };
  if (!scaledPreview) {
    // A finger drag scrolls the terminal like a desktop wheel: scrollback, or arrow keys in an
    // alternate-screen app (HS2-KFBRSB).
    const scrollRows = createTerminalLineScroller({
        rowHeight: () => {
          const screen = terminal.element?.querySelector<HTMLElement>('.xterm-screen');
          return screen && terminal.rows ? screen.getBoundingClientRect().height / terminal.rows : 0;
        },
        alternateScreen: () => terminal.buffer.active.type === 'alternate',
        applicationCursorKeys: () => terminal.modes.applicationCursorKeysMode,
        scrollLines: (lines) => {
          terminal.scrollLines(lines);
        },
        sendInput: (data) => {
          terminal.input(data, true);
        },
      }),
      touchScroll = createTouchScrollController({
        wheel: scrollRows,
        frame: (callback) => {
          const handle = window.requestAnimationFrame(callback);
          return () => {
            window.cancelAnimationFrame(handle);
          };
        },
      }),
      // A still one-finger hold selects the word under the finger; dragging on extends the range and
      // the lift asks for the terminal edit menu (HS2-KKP8YJ, HS2-EYR96N).
      touchSelection = createTouchSelectionController({
        get cols() {
          return terminal.cols;
        },
        geometry: () => {
          const screen = terminal.element?.querySelector<HTMLElement>('.xterm-screen');
          if (!screen || !terminal.cols || !terminal.rows) return undefined;
          return {
            rect: screen.getBoundingClientRect(),
            cols: terminal.cols,
            rows: terminal.rows,
            viewportY: terminal.buffer.active.viewportY,
          };
        },
        lineText: (row) => terminal.buffer.active.getLine(row)?.translateToString(false) ?? '',
        select: ({ col, row, length }) => {
          terminal.select(col, row, length);
        },
        clearSelection: () => {
          terminal.clearSelection();
        },
        scrollLines: (lines) => {
          terminal.scrollLines(lines);
        },
        frame: (callback) => {
          const handle = window.requestAnimationFrame(callback);
          return () => {
            window.cancelAnimationFrame(handle);
          };
        },
      }),
      longPress = createLongPressController({
        onLongPress: (point) => {
          touchSelection.begin(point);
        },
        schedule: (callback, delay) => {
          const handle = window.setTimeout(callback, delay);
          return () => {
            window.clearTimeout(handle);
          };
        },
      }),
      touchStart = (event: TouchEvent) => {
        const touch = event.touches.length === 1 ? event.touches[0] : undefined;
        if (!touch) {
          touchScroll.cancel();
          longPress.cancel();
          return;
        }
        // A new touch on the terminal drops an earlier touch selection, as tapping elsewhere does in text.
        if (terminal.hasSelection()) touchSelection.clear();
        touchScroll.start({ y: touch.clientY, time: event.timeStamp });
        longPress.start({ x: touch.clientX, y: touch.clientY });
      },
      touchMove = (event: TouchEvent) => {
        const touch = event.touches.length === 1 ? event.touches[0] : undefined;
        if (!touch) return;
        longPress.move({ x: touch.clientX, y: touch.clientY });
        // A finger that already long-pressed extends its selection and never also scrolls the terminal.
        if (longPress.fired) {
          touchSelection.extend({ x: touch.clientX, y: touch.clientY });
          event.preventDefault();
          return;
        }
        if (touchScroll.move({ y: touch.clientY, time: event.timeStamp })) {
          longPress.cancel();
          event.preventDefault();
        }
      },
      touchEnd = (event: TouchEvent) => {
        const touch = event.changedTouches[0];
        touchScroll.end(touch ? { y: touch.clientY, time: event.timeStamp } : undefined);
        // The lift that ends a long press must not also tap-focus the terminal and raise the keyboard;
        // it opens the edit menu where the finger lifted.
        const point = longPress.origin;
        if (!longPress.end()) return;
        event.preventDefault();
        touchSelection.finish();
        element.dispatchEvent(
          new CustomEvent<TerminalEditMenuDetail>(TERMINAL_EDIT_MENU_EVENT, {
            bubbles: true,
            detail: {
              x: touch?.clientX ?? point?.x ?? 0,
              y: touch?.clientY ?? point?.y ?? 0,
              selection: terminal.hasSelection(),
            },
          }),
        );
      },
      touchCancel = () => {
        touchScroll.cancel();
        longPress.cancel();
        touchSelection.finish();
      },
      // Android raises a native context menu for a long press; the terminal's own edit menu replaces it.
      suppressTouchContextMenu = (event: Event) => {
        if (longPress.active) event.preventDefault();
      };
    element.addEventListener('touchstart', touchStart, { passive: true });
    element.addEventListener('touchmove', touchMove, { passive: false });
    element.addEventListener('touchend', touchEnd);
    element.addEventListener('touchcancel', touchCancel);
    element.addEventListener('contextmenu', suppressTouchContextMenu);
    own(() => {
      touchScroll.cancel();
      longPress.cancel();
      element.removeEventListener('touchstart', touchStart);
      element.removeEventListener('touchmove', touchMove);
      element.removeEventListener('touchend', touchEnd);
      element.removeEventListener('touchcancel', touchCancel);
      element.removeEventListener('contextmenu', suppressTouchContextMenu);
    });
    element.addEventListener('click', focusTerminal);
    element.addEventListener('focusin', focus);
    element.addEventListener('focusout', focus);
    element.addEventListener('pointerdown', signalInteraction);
    element.addEventListener('focusin', signalInteraction);
    // Typing, pasting, and text entry (including a phone keyboard's composition) are the human input
    // that keeps this viewport's sizing authority fresh; xterm's own query replies are not (HS2-1YX5VS).
    // Capture them: xterm stops the propagation of every key it handles.
    for (const type of TERMINAL_USER_INPUT_EVENTS) element.addEventListener(type, signalInteractionThrottled, true);
    element.addEventListener('pointerdown', reconnectNow);
    element.addEventListener('focusin', reconnectNow);
    own(() => {
      element.removeEventListener('pointerdown', reconnectNow);
      element.removeEventListener('focusin', reconnectNow);
      element.removeEventListener('click', focusTerminal);
      element.removeEventListener('focusin', focus);
      element.removeEventListener('focusout', focus);
      element.removeEventListener('pointerdown', signalInteraction);
      element.removeEventListener('focusin', signalInteraction);
      for (const type of TERMINAL_USER_INPUT_EVENTS)
        element.removeEventListener(type, signalInteractionThrottled, true);
    });
  }
  // Typing after a quiet spell holds the input and probes the socket at once (HS2-J52ZJ7): the reply
  // releases it, and no reply within the timeout abandons the socket so the fresh one replays it.
  // A half-open socket can otherwise swallow keystrokes for up to the 15 s stale window.
  const holdInputBehindProbe = (current: WebSocket, value: string) => {
    pendingInput = bufferTerminalInput(pendingInput, value);
    if (inputProbe !== undefined) return;
    element.dataset.inputHeld = 'true';
    current.send(terminalPing(++pingSeq));
    inputProbe = window.setTimeout(() => {
      inputProbe = undefined;
      if (socket !== current) return;
      abandonSocket();
      reconnectNow();
    }, TERMINAL_INPUT_PROBE_TIMEOUT_MS);
  };
  const sendInput = (value: string) => {
    // An ended terminal has no program left to type into (HS2-QWT94V).
    if (scaledPreview || tiled || ended || parked) return;
    const current = socket;
    if (current?.readyState === WebSocket.OPEN && !socketStale()) {
      if (
        terminalInputNeedsProbe({
          livenessSupported,
          lastInboundAt,
          now: Date.now(),
          probing: inputProbe !== undefined,
        })
      ) {
        holdInputBehindProbe(current, value);
        return;
      }
      // Sending input is not an interaction: only the DOM events below are, so xterm's automatic
      // replies to the program's queries cannot hand PTY sizing back and forth between idle viewers
      // (HS2-1YX5VS). Those replies take `sendReply` instead (HS2-0GZZHV).
      current.send(value);
      return;
    }
    pendingInput = bufferTerminalInput(pendingInput, value);
    reconnectNow();
  };
  // The emulator's own replies to the program's queries and its focus reports (HS2-0GZZHV). Only
  // the viewer the server names as the answerer forwards them, from any presentation, a grid tile
  // included; typed input is unaffected. A reply never waits for a reconnect: the query it answers
  // belonged to a connection that is gone.
  const sendReply = (value: string) => {
    if (!answeringQueries || replayParses > 0) return;
    const current = socket;
    if (current?.readyState !== WebSocket.OPEN || socketStale()) return;
    if (inputProbe !== undefined) {
      // Keep order behind typed input that waits for the probe.
      pendingInput = bufferTerminalInput(pendingInput, value);
      return;
    }
    current.send(value);
  };
  const userInput = trackTerminalUserInput(terminal);
  own(() => {
    userInput.dispose();
  });
  let pasting = false;
  const input = terminal.onData((value) => {
    if (!userInput.wasUserInput() && !pasting) {
      sendReply(value);
      return;
    }
    // A sticky key-bar modifier applies to the next typed character (HS2-CKS78M), never to a paste.
    const active = pasting ? undefined : modifiers?.current();
    if (active && terminalModifiersActive(active)) {
      const modified = applyTerminalModifiersToText(value, active);
      if (modified !== value) modifiers?.consume();
      sendInput(modified);
      return;
    }
    sendInput(value);
  });
  own(() => {
    input.dispose();
  });
  // Clear Terminal (HS2-N2AG8V) is a view action for every viewport of the terminal, previews included:
  // xterm drops the scrollback and screen but keeps the cursor's line, so the prompt stays usable.
  const clearDisplay = () => {
    terminal.clear();
  };
  element.addEventListener(TERMINAL_CLEAR_EVENT, clearDisplay);
  own(() => {
    element.removeEventListener(TERMINAL_CLEAR_EVENT, clearDisplay);
  });
  if (!scaledPreview) {
    const sendSpecialKey = (event: Event) => {
      const key = (event as CustomEvent<{ key: TerminalSpecialKey }>).detail.key,
        sequence = encodeTerminalKey(key, modifiers?.current() ?? NO_TERMINAL_MODIFIERS, {
          applicationCursor: terminal.modes.applicationCursorKeysMode,
        });
      if (!sequence) return;
      signalInteractionThrottled();
      modifiers?.consume();
      // Typing into the terminal returns the viewport to the newest output, as a physical key does.
      terminal.scrollToBottom();
      sendInput(sequence);
    };
    element.addEventListener(TERMINAL_KEY_EVENT, sendSpecialKey);
    own(() => {
      element.removeEventListener(TERMINAL_KEY_EVENT, sendSpecialKey);
    });
    // Phone clipboard actions (HS2-FRB545): snapshot the active buffer as selectable text, and paste
    // through xterm so bracketed-paste mode and newline normalization match a desktop paste.
    const readText = (event: Event) => {
      const detail = (event as CustomEvent<TerminalReadTextDetail>).detail;
      detail.text = detail.selectionOnly ? terminal.getSelection() : terminalBufferText(terminal.buffer.active);
    };
    const paste = (event: Event) => {
      const text = (event as CustomEvent<TerminalPasteDetail>).detail.text;
      if (!text) return;
      signalInteractionThrottled();
      terminal.scrollToBottom();
      pasting = true;
      try {
        terminal.paste(text);
      } finally {
        pasting = false;
      }
    };
    element.addEventListener(TERMINAL_READ_TEXT_EVENT, readText);
    element.addEventListener(TERMINAL_PASTE_EVENT, paste);
    own(() => {
      element.removeEventListener(TERMINAL_READ_TEXT_EVENT, readText);
      element.removeEventListener(TERMINAL_PASTE_EVENT, paste);
    });
    // Terminal search (HS2-TWZSZF): xterm's search addon loads on the first query. It selects the active
    // match and scrolls it into view, and (HS2-M5QPED) highlights every match with theme-token
    // decorations and reports the active index and match count, including re-counts after new output.
    // Decorations are xterm's proposed API, so only a searched terminal turns it on; nothing else here
    // calls a proposed API (registerDecoration, markers, unicode, character joiners).
    //
    // The addon steps from the terminal's selection, which xterm clears on a resize that changes rows and
    // leaves at stale cells after a reflow, and it counts against a match list it refreshes only 200 ms
    // after the resize. Its own post-resize re-search then lands on the last match, and a step restarts
    // from the first or reports no active match (HS2-SWY5DQ). So the viewport remembers the active match's
    // index and, after a resize, re-anchors the addon there through its public API: before a step, and
    // whenever the addon's own re-search reports a different match, until one confirms it.
    let searchAddon: SearchAddon | undefined,
      searchQuery = '',
      contrastBeforeSearch: number | undefined,
      activeIndex = -1,
      resultCount = 0,
      anchorAfterResize = false,
      // Whether the active match was on screen, kept current outside resizes, and its value when a resize
      // began: a resize reveals the active match only if the reader was looking at it (HS2-X96PS0).
      activeMatchVisible = false,
      revealAfterResize = false,
      searching = false,
      holdResults: ((results: TerminalSearchResults) => void) | undefined;
    // HS2-1930X3: the DOM renderer leaves inverse default-color text unadjusted on a highlight, so while
    // matches are highlighted a scoped style gives that text the contrast xterm gives every other cell.
    let searchContrastStyle: HTMLStyleElement | undefined;
    const showInverseMatchContrast = (decorations: TerminalSearchDecorationColors) => {
      element.dataset.terminalSearchContrast ??= String((searchContrastScopes += 1));
      const css = inverseSearchMatchContrastCss(
        `[data-terminal-search-contrast="${element.dataset.terminalSearchContrast}"]`,
        // The active match is also selected, and the DOM renderer paints a selected cell in the opaque
        // selection color instead of the match color.
        [
          decorations.matchBackground,
          decorations.activeMatchBackground,
          ...terminalSelectionOpaqueColors(terminal.options.theme ?? {}),
        ],
        terminal.options.theme?.background ?? '',
        TERMINAL_SEARCH_MINIMUM_CONTRAST,
      );
      if (!searchContrastStyle) {
        searchContrastStyle = element.ownerDocument.createElement('style');
        searchContrastStyle.dataset.terminalSearchContrastStyle = '';
        element.append(searchContrastStyle);
      }
      if (searchContrastStyle.textContent !== css) searchContrastStyle.textContent = css;
    };
    const hideInverseMatchContrast = () => {
      searchContrastStyle?.remove();
      searchContrastStyle = undefined;
    };
    own(hideInverseMatchContrast);
    const searchOptions = (incremental: boolean) => {
      const decorations = resolveTerminalSearchDecorations(element);
      showInverseMatchContrast(decorations);
      return { incremental, decorations };
    };
    const selectionOnScreen = () => {
      const range = terminal.getSelectionPosition(),
        top = terminal.buffer.active.viewportY;
      return range !== undefined && range.start.y >= top && range.end.y < top + terminal.rows;
    };
    const trackActiveMatch = () => {
      if (!anchorAfterResize) activeMatchVisible = searchQuery !== '' && activeIndex >= 0 && selectionOnScreen();
    };
    // Bring the re-anchored active match back on screen, centered, unless it already is.
    const revealActiveMatch = () => {
      const range = terminal.getSelectionPosition();
      if (!range || selectionOnScreen()) return;
      terminal.scrollToLine(Math.max(0, range.start.y - Math.floor(terminal.rows / 2)));
    };
    const publishResults = (results: TerminalSearchResults) => {
      activeIndex = results.resultIndex;
      resultCount = results.resultCount;
      trackActiveMatch();
      element.dispatchEvent(new CustomEvent(TERMINAL_SEARCH_RESULTS_EVENT, { bubbles: true, detail: results }));
    };
    // Calls the viewport makes itself, so their reports are told apart from the addon's own re-searches.
    const searchSelf = <T>(call: () => T): T => {
      searching = true;
      try {
        return call();
      } finally {
        searching = false;
      }
    };
    // Select the remembered match again: re-highlight the reflowed buffer so the addon counts against it,
    // select the first match from an empty selection, and step once per index. Reports while stepping are
    // held back so the count never shows the matches passed on the way, and the scroll position the reflow
    // left is kept, as the addon's own re-search keeps it.
    const reanchorSearch = (reveal = false) => {
      const addon = searchAddon,
        target = activeIndex;
      if (!addon || !searchQuery || target < 0 || target >= resultCount) return;
      const viewportY = terminal.buffer.active.viewportY,
        options = searchOptions(false);
      let held: TerminalSearchResults | undefined;
      holdResults = (results) => {
        held = results;
      };
      try {
        addon.clearDecorations();
        terminal.clearSelection();
        let index = 0;
        while (index <= target && addon.findNext(searchQuery, options)) index += 1;
      } finally {
        holdResults = undefined;
        if (reveal) revealActiveMatch();
        else terminal.scrollToLine(viewportY);
        if (held) publishResults(held);
      }
    };
    const search = (event: Event) => {
      const detail = (event as CustomEvent<TerminalSearchDetail>).detail;
      // A step or an edit after a resize starts from the remembered match, not from the reflowed buffer's edge.
      if (!detail.query) anchorAfterResize = false;
      else if (anchorAfterResize) reanchorSearch();
      const previousQuery = searchQuery;
      searchQuery = detail.query;
      if (!detail.query) {
        activeIndex = -1;
        resultCount = 0;
        if (searchAddon) {
          searchAddon.clearDecorations();
          terminal.clearSelection();
        }
        hideInverseMatchContrast();
        if (contrastBeforeSearch !== undefined) {
          terminal.options.minimumContrastRatio = contrastBeforeSearch;
          contrastBeforeSearch = undefined;
        }
        detail.found = false;
        return;
      }
      // A highlight replaces the cell background under text of any color, so while matches are highlighted
      // xterm raises text contrast to AA (inverse default-color text gets its own rule, HS2-1930X3).
      if (contrastBeforeSearch === undefined) {
        contrastBeforeSearch = terminal.options.minimumContrastRatio ?? 1;
        terminal.options.minimumContrastRatio = TERMINAL_SEARCH_MINIMUM_CONTRAST;
      }
      if (!searchAddon) {
        terminal.options.allowProposedApi = true;
        const addon = new SearchAddon({ highlightLimit: TERMINAL_SEARCH_HIGHLIGHT_LIMIT });
        searchAddon = addon;
        terminal.loadAddon(addon);
        const resultsListener = addon.onDidChangeResults((change) => {
          const results: TerminalSearchResults = { resultIndex: change.resultIndex, resultCount: change.resultCount };
          if (holdResults) {
            holdResults(results);
            return;
          }
          // The addon's own re-search after a resize: one that moved the active match re-anchors once the
          // addon has returned, and one that kept it ends the watch.
          if (anchorAfterResize && !searching) {
            if (activeIndex >= 0 && results.resultIndex !== activeIndex && activeIndex < results.resultCount) {
              resultCount = results.resultCount;
              queueMicrotask(() => {
                if (!anchorAfterResize) return;
                anchorAfterResize = false;
                reanchorSearch(revealAfterResize);
              });
              return;
            }
            anchorAfterResize = false;
            if (revealAfterResize) revealActiveMatch();
          }
          publishResults(results);
        });
        const resizeListener = terminal.onResize(() => {
          if (!searchQuery || activeIndex < 0) return;
          // A drag resizes repeatedly; the first resize of the run captures what the reader saw.
          if (!anchorAfterResize) revealAfterResize = activeMatchVisible;
          anchorAfterResize = true;
        });
        const scrollListener = terminal.onScroll(trackActiveMatch);
        own(() => {
          resultsListener.dispose();
          resizeListener.dispose();
          scrollListener.dispose();
        });
      }
      // Re-applying the unchanged query (a terminal resumed into the drawer or full screen after its
      // selection was dropped) keeps the remembered match rather than stepping from the buffer's edge
      // (HS2-7HPXCY); only an edit or an explicit step moves it.
      if (detail.incremental && detail.query === previousQuery && activeIndex >= 0 && activeIndex < resultCount) {
        searchSelf(() => {
          reanchorSearch();
        });
        detail.found = true;
        return;
      }
      const addon = searchAddon,
        options = searchOptions(detail.incremental),
        step = () =>
          detail.direction === 'previous'
            ? addon.findPrevious(detail.query, options)
            : addon.findNext(detail.query, options);
      // Stepping back from the only match reports no match and drops the selection once before the addon
      // wraps, so a manual step retries once; a query that is really absent fails both times.
      detail.found = searchSelf(() => step() || (!detail.incremental && step()));
    };
    element.addEventListener(TERMINAL_SEARCH_EVENT, search);
    own(() => {
      element.removeEventListener(TERMINAL_SEARCH_EVENT, search);
    });
    // A scheme change repaints the highlights in the new scheme's colors, keeping the active match.
    own(
      watchTerminalScheme(() => {
        if (!searchAddon || !searchQuery || !element.isConnected) return;
        const addon = searchAddon;
        if (anchorAfterResize) reanchorSearch();
        addon.clearDecorations();
        searchSelf(() => addon.findNext(searchQuery, searchOptions(true)));
      }),
    );
    // An open search reaches a terminal whose runtime loaded after the query was typed (and, from
    // `resume`, one restored from the parked pool into the drawer after the selection changed).
    element.dispatchEvent(new CustomEvent(TERMINAL_SEARCH_READY_EVENT, { bubbles: true }));
  }
  if (parked) park();
  else connect();
  if (mountFocusAllowed) {
    const focusIfCurrent = (force = false) => {
      if (disposed || !mountFocusAllowed || !terminal.element) return;
      // Once the requested focus landed, later retries must not reclaim it: a control that took focus
      // and then unmounted (the phone focus-mode Exit pill) leaves <body> active, and refocusing
      // here would re-enter the mode the user just left (HS2-Y9VK3C).
      if (!force && !focusRequested) return;
      const active = document.activeElement,
        activeTile =
          active instanceof Element ? active.closest<HTMLElement>('[data-component="terminal-tile"]') : undefined,
        sameTerminalCard =
          activeTile?.dataset.terminalKey === `${element.dataset.projectId}:${element.dataset.terminalId}`;
      if (
        !force &&
        !focusYieldsToNewTerminal(active) &&
        !element.contains(active) &&
        !element.closest('[data-magnified="true"]')?.contains(active) &&
        !sameTerminalCard
      )
        return;
      terminal.focus();
      claim();
    };
    focusIfCurrent(true);
    window.requestAnimationFrame(() => {
      focusIfCurrent();
      window.setTimeout(focusIfCurrent, TERMINAL_FOCUS_RETRY_MS);
    });
    // The creating menu may hand focus back to its trigger after these retries (a closing dropdown
    // restores focus late under load); reclaim it within a bounded window (HS2-FB4DKM). Any user
    // press or keystroke ends the window, so focus the user moves on purpose is never taken back.
    const reclaim = (event: FocusEvent) => {
        // Only a closed dropdown's restored trigger yields: a menu the user reopens keeps its focus.
        const menu =
          event.target instanceof Element ? event.target.closest<HTMLElement>('[data-component="popup-menu"]') : null;
        if (menu && !isPopupMenuOpen(menu)) focusIfCurrent(true);
      },
      stopReclaim = () => {
        document.removeEventListener('focusin', reclaim, true);
        document.removeEventListener('pointerdown', stopReclaim, true);
        document.removeEventListener('keydown', stopReclaim, true);
        window.clearTimeout(reclaimWindow);
      },
      reclaimWindow = window.setTimeout(stopReclaim, TERMINAL_INITIAL_FOCUS_WINDOW_MS);
    document.addEventListener('focusin', reclaim, true);
    document.addEventListener('pointerdown', stopReclaim, true);
    document.addEventListener('keydown', stopReclaim, true);
    own(stopReclaim);
  }
}
