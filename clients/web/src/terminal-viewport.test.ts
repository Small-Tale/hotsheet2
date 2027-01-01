import { Terminal } from '@xterm/xterm';
import { describe, expect, it } from 'vitest';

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
  TERMINAL_GESTURE_CLAIM_WINDOW_MS,
  TERMINAL_INPUT_PROBE_TIMEOUT_MS,
  TERMINAL_PENDING_INPUT_LIMIT,
  TERMINAL_PREVIEW_NATURAL_HEIGHT,
  TERMINAL_PREVIEW_NATURAL_WIDTH,
  TERMINAL_PREVIEW_SCROLLBACK,
  TERMINAL_QUIET_INPUT_AFTER_MS,
  TERMINAL_RAIL_RESIZE_END_EVENT,
  TERMINAL_STALE_AFTER_MS,
  terminalBrowserWebSocketUrl,
  terminalDedicatedGridSize,
  terminalDisplayGrid,
  terminalFittedFontSize,
  terminalGestureClaimAtMount,
  terminalGestureClaimDue,
  terminalInputNeedsProbe,
  terminalInverseScalePercent,
  terminalMirrorsPty,
  terminalMobileOwnRows,
  terminalPhysicalScale,
  terminalPreviewGridAspect,
  terminalPreviewScale,
  terminalReconnectDelay,
  terminalResizeClaim,
  terminalResizeHold,
  terminalScrollbackLimit,
  terminalShouldUseWebgl,
  terminalTileLayout,
  terminalTileSizing,
  terminalUsesMobile80xM,
  terminalViewportClaimsSizing,
  terminalViewportScale,
  terminalViewportShouldAutoFocus,
  terminalWindowsPty,
} from './terminal-viewport';

describe('terminal viewport protocol', () => {
  it('builds a credential-free same-origin attach URL', () => {
    expect(
      terminalBrowserWebSocketUrl('/__hotsheet/project-api/project%20one', 'codex/main', {
        protocol: 'https:',
        host: 'hs.test',
      }),
    ).toBe('wss://hs.test/__hotsheet/project-api/project%20one/terminals/codex%2Fmain/attach');
  });
  it('encodes leased viewport identity, focus, visibility, interaction, and bounded finite dimensions', () => {
    // interacting defaults to false (a heartbeat/geometry claim) so it can't advance the arbiter's recency (HS2-3ZBQDG).
    expect(JSON.parse(terminalResizeClaim('viewer-1', 0, 24.9, true, false))).toEqual({
      resize: { viewer_id: 'viewer-1', cols: 1, rows: 24, focus: true, visible: false, interacting: false },
    });
    expect(JSON.parse(terminalResizeClaim('viewer-2', Number.NaN, Number.POSITIVE_INFINITY, false, false))).toEqual({
      resize: { viewer_id: 'viewer-2', cols: 1, rows: 1, focus: false, visible: false, interacting: false },
    });
    // A genuine interaction (tap/keystroke) marks the claim interacting so this device takes over sizing.
    expect(JSON.parse(terminalResizeClaim('viewer-3', 100, 40, true, true, true))).toEqual({
      resize: { viewer_id: 'viewer-3', cols: 100, rows: 40, focus: true, visible: true, interacting: true },
    });
    // A read-only preview cannot answer the program's queries; the server assumes every other viewer can (HS2-0GZZHV).
    expect(JSON.parse(terminalResizeClaim('preview', 80, 24, false, true, false, false))).toEqual({
      resize: {
        viewer_id: 'preview',
        cols: 80,
        rows: 24,
        focus: false,
        visible: true,
        interacting: false,
        answers_queries: false,
      },
    });
  });
  it('accepts only valid server size broadcasts', () => {
    expect(parseTerminalSizeMessage('{"pty_size":{"cols":120,"rows":40},"driven_by":"viewer-1"}')).toEqual({
      pty_size: { cols: 120, rows: 40 },
      driven_by: 'viewer-1',
    });
    // The query answerer (HS2-0GZZHV) is a viewer id or null.
    expect(
      parseTerminalSizeMessage('{"pty_size":{"cols":80,"rows":24},"driven_by":null,"answered_by":"viewer-2"}'),
    ).toEqual({ pty_size: { cols: 80, rows: 24 }, driven_by: null, answered_by: 'viewer-2' });
    expect(parseTerminalSizeMessage('{"pty_size":{"cols":80,"rows":24},"answered_by":7}')).toBeUndefined();
    expect(parseTerminalSizeMessage('terminal text')).toBeUndefined();
    expect(parseTerminalSizeMessage('{"pty_size":{"cols":0,"rows":40}}')).toBeUndefined();
    // A Windows server names its ConPTY backend (HS2-X4RZA7).
    const conpty = parseTerminalSizeMessage('{"pty_size":{"cols":45,"rows":60},"pty_backend":"conpty"}');
    expect(conpty).toEqual({ pty_size: { cols: 45, rows: 60 }, pty_backend: 'conpty' });
    expect(conpty && terminalWindowsPty(conpty)).toEqual({ backend: 'conpty' });
    expect(terminalWindowsPty({ pty_size: { cols: 80, rows: 24 } })).toBeUndefined();
    expect(terminalWindowsPty({ pty_size: { cols: 80, rows: 24 }, pty_backend: 'unix' })).toBeUndefined();
    expect(parseTerminalSizeMessage('{"pty_size":{"cols":80,"rows":24},"pty_backend":1}')).toBeUndefined();
  });
  it('recognizes only the explicit replacement replay control', () => {
    expect(isTerminalReplacementReplay('{"terminal_replay":"replace"}')).toBe(true);
    expect(isTerminalReplacementReplay('{"terminal_replay":"append"}')).toBe(false);
    expect(isTerminalReplacementReplay('{"pty_size":{"cols":80,"rows":24}}')).toBe(false);
    expect(isTerminalReplacementReplay('terminal text')).toBe(false);
  });
  it('caps exponential reconnect backoff', () => {
    expect([0, 1, 2, 8].map(terminalReconnectDelay)).toEqual([250, 500, 1000, 8000]);
  });
  it('queues input typed while reconnecting, keeping the newest keys within the bound (HS2-A1R38J)', () => {
    expect(bufferTerminalInput('', 'ec')).toBe('ec');
    expect(bufferTerminalInput('ec', 'ho')).toBe('echo');
    expect(bufferTerminalInput('abcd', 'ef', 4)).toBe('cdef');
    expect(bufferTerminalInput('', 'x'.repeat(TERMINAL_PENDING_INPUT_LIMIT + 3))).toHaveLength(
      TERMINAL_PENDING_INPUT_LIMIT,
    );
  });
  it('holds input typed after a quiet spell behind a probe, in order, only for liveness servers (HS2-J52ZJ7)', () => {
    const at = (quietMs: number, probing = false, livenessSupported = true) =>
      terminalInputNeedsProbe({ livenessSupported, lastInboundAt: 10_000, now: 10_000 + quietMs, probing });
    expect(TERMINAL_QUIET_INPUT_AFTER_MS).toBe(3_000);
    // The probe settles well inside the 15 s stale window that previously swallowed keystrokes.
    expect(TERMINAL_QUIET_INPUT_AFTER_MS + TERMINAL_INPUT_PROBE_TIMEOUT_MS).toBeLessThan(TERMINAL_STALE_AFTER_MS);
    expect(at(0)).toBe(false);
    expect(at(TERMINAL_QUIET_INPUT_AFTER_MS)).toBe(false);
    expect(at(TERMINAL_QUIET_INPUT_AFTER_MS + 1)).toBe(true);
    // Once a probe is in flight, later keys queue behind the held ones even if a frame just arrived.
    expect(at(0, true)).toBe(true);
    // A server that never announced liveness never answers a probe, so its input is never held.
    expect(at(60_000, false, false)).toBe(false);
    expect(at(0, true, false)).toBe(false);
  });
  it('sends a final resize claim shortly after a drag settles', () => {
    expect(TERMINAL_FOCUS_RETRY_MS).toBe(120);
  });
  it('uses one explicit drawer-resize completion event', () => {
    expect(TERMINAL_DRAWER_RESIZE_END_EVENT).toBe('hotsheet-terminal-drawer-resize-end');
    expect(TERMINAL_RAIL_RESIZE_END_EVENT).toBe('hotsheet-terminal-rail-resize-end');
  });
  it('holds every terminal through a rail drag and only drawer terminals through a drawer drag (HS2-85Y420)', () => {
    expect(terminalResizeHold('horizontal', false)).toBe('rail');
    expect(terminalResizeHold('horizontal', true)).toBe('rail');
    expect(terminalResizeHold('vertical', true)).toBe('drawer');
    expect(terminalResizeHold('vertical', false)).toBeUndefined();
    expect(terminalResizeHold(undefined, true)).toBeUndefined();
    expect(terminalResizeHold('', false)).toBeUndefined();
  });
  it('focuses only the exact newly created project Terminal', () => {
    const request = { projectId: 'project-a', terminalId: 'new-terminal' };
    expect(terminalViewportShouldAutoFocus(request, 'project-a', 'new-terminal')).toBe(true);
    expect(terminalViewportShouldAutoFocus(request, 'project-a', 'old-terminal')).toBe(false);
    expect(terminalViewportShouldAutoFocus(request, 'project-b', 'new-terminal')).toBe(false);
    expect(terminalViewportShouldAutoFocus(undefined, 'project-a', 'new-terminal')).toBe(false);
  });
  it('letterboxes smaller PTYs and always contains larger PTYs without clipping', () => {
    expect(terminalViewportScale(120, 40, 80, 24)).toBe(1);
    expect(terminalViewportScale(80, 24, 100, 30)).toBe(0.8);
    expect(terminalViewportScale(40, 12, 120, 40)).toBe(0.3);
  });
  it('fills one tile axis while centering a wider terminal grid without stretching it (HS2-BWSPMJ)', () => {
    const layout = terminalTileLayout(800, 300, 500, 300);
    expect(layout).toEqual({ scale: 0.625, x: 0, y: 56.25 });
    expect(800 * layout!.scale).toBe(500);
    expect((300 * layout!.scale) / 300).toBe(0.625);
  });
  it('uniformly scales the fixed 80 by 24 dashboard surface without changing its aspect', () => {
    expect([TERMINAL_PREVIEW_NATURAL_WIDTH, TERMINAL_PREVIEW_NATURAL_HEIGHT]).toEqual([1280, 768]);
    expect(terminalPreviewScale(640, 384)).toBe(0.5);
    expect(terminalPreviewScale(640, 240)).toBe(0.3125);
    expect(terminalPreviewScale(0, 384)).toBe(0);
    // A mirroring preview fits its grid footprint on the canvas instead (HS2-RBS46R).
    expect(terminalPreviewScale(318, 199, 1227, 767)).toBeCloseTo(199 / 767);
    expect(terminalPreviewScale(318, 199, 0, 767)).toBe(0);
    expect(terminalPhysicalScale(1281, 767, 1280, 768)).toBeCloseTo(1280 / 1281);
    expect(terminalPhysicalScale(0, 767, 1280, 768)).toBe(0);
  });
  it('publishes a mirrored grid aspect only once the grid has a size (HS2-RBS46R)', () => {
    expect(terminalPreviewGridAspect(721, 450)).toBe(1.6022);
    expect(terminalPreviewGridAspect(1280, 768)).toBe(1.6667);
    expect(terminalPreviewGridAspect(0, 450)).toBeUndefined();
    expect(terminalPreviewGridAspect(721, 0)).toBeUndefined();
    expect(terminalPreviewGridAspect(Number.NaN, 450)).toBeUndefined();
  });
  it('iteratively fits an interactive fixed grid by its measured physical scale', () => {
    expect(terminalFittedFontSize(13, 1.05)).toBeCloseTo(13.65);
    expect(terminalFittedFontSize(8, 0.25)).toBe(4);
    expect(terminalFittedFontSize(Number.NaN, 1)).toBe(4);
  });
  it('expands a scaled mobile xterm layout so its scrollbar paints at the visible edge (HS2-QBMVFQ)', () => {
    expect(terminalInverseScalePercent(0.5)).toBe('200%');
    expect(terminalInverseScalePercent(0.8)).toBe('125%');
    expect(terminalInverseScalePercent(1)).toBe('100%');
    expect(terminalInverseScalePercent(0)).toBe('100%');
    expect(terminalInverseScalePercent(Number.NaN)).toBe('100%');
  });
  it('does not duplicate deep scrollback into read-only dashboard previews', () => {
    // Before the server answers, the conservative historical limits apply (HS2-Y5DYC0).
    expect(TERMINAL_PREVIEW_SCROLLBACK).toBe(0);
    expect(terminalScrollbackLimit('scaled-preview', true)).toBe(0);
    expect(terminalScrollbackLimit('interactive', true)).toBe(1_000);
    expect(terminalScrollbackLimit('interactive', false)).toBe(5_000);
  });
  it('uses DOM on Apple WebKit and Chromium, retaining WebGL on Firefox', () => {
    expect(
      terminalShouldUseWebgl(
        'Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 Safari/604.1',
      ),
    ).toBe(false);
    expect(
      terminalShouldUseWebgl(
        'Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 CriOS/150.0 Mobile/15E148 Safari/604.1',
      ),
    ).toBe(false);
    expect(terminalShouldUseWebgl('Mozilla/5.0 (Macintosh) AppleWebKit/605.1.15 Version/27.0 Safari/605.1.15')).toBe(
      false,
    );
    expect(terminalShouldUseWebgl('Mozilla/5.0 AppleWebKit/537.36 Chrome/150.0.0.0 Safari/537.36')).toBe(false);
    expect(terminalShouldUseWebgl('Mozilla/5.0 Edg/150.0.0.0')).toBe(false);
    expect(terminalShouldUseWebgl('Mozilla/5.0 OPR/120.0.0.0')).toBe(false);
    expect(terminalShouldUseWebgl('Mozilla/5.0 Gecko/20100101 Firefox/150.0')).toBe(true);
  });
  it('uses 80xM for mobile interactive surfaces but keeps preview tiles at 80x24', () => {
    expect(terminalUsesMobile80xM(true, true, false, false)).toBe(true);
    expect(terminalUsesMobile80xM(true, false, false, true)).toBe(true);
    expect(terminalUsesMobile80xM(true, true, true, false)).toBe(false);
    expect(terminalUsesMobile80xM(false, true, false, false)).toBe(false);
    expect(terminalUsesMobile80xM(false, false, false, true)).toBe(false);
  });
  it('removes only a leading styled zsh partial-line marker from late fixed-grid replay', () => {
    const encode = (value: string) => new TextEncoder().encode(value),
      decode = (value: Uint8Array) => new TextDecoder().decode(value);
    expect(
      decode(stripLeadingZshPromptEolMark(encode('\u001b[1m\u001b[7m%\u001b[27m\u001b[1m\u001b[0m\r\nprompt % '))),
    ).toBe('prompt % ');
    expect(decode(stripLeadingZshPromptEolMark(encode('%\r\nprompt % ')))).toBe('%\r\nprompt % ');
    expect(decode(stripLeadingZshPromptEolMark(encode('\u001b[7m% intentional\u001b[0m')))).toBe(
      '\u001b[7m% intentional\u001b[0m',
    );
  });
  it('reserves one physical containment row in dedicated terminals', () => {
    expect(terminalDedicatedGridSize(100, 30)).toEqual({ cols: 100, rows: 29 });
    expect(terminalDedicatedGridSize(1, 1)).toEqual({ cols: 1, rows: 1 });
  });
  it('keeps dashboard grids at one immutable 80 by 24 canonical geometry', () => {
    expect([
      TERMINAL_DASHBOARD_COLS,
      TERMINAL_DASHBOARD_ROWS,
      TERMINAL_DASHBOARD_FONT_SIZE,
      TERMINAL_DASHBOARD_LINE_HEIGHT,
    ]).toEqual([80, 24, 24, 1.085]);
  });
  it('claims a scaled 80x24 grid for every grid tile, never a fitted small PTY (HS2-JQCGQF)', () => {
    expect(terminalTileSizing()).toEqual({ canClaim: true, grid: { cols: 80, rows: 24 } });
    expect(terminalTileSizing().grid).toEqual({ cols: TERMINAL_DASHBOARD_COLS, rows: TERMINAL_DASHBOARD_ROWS });
  });
  it('bases sizing claims on presentation mode instead of keyboard focus', () => {
    expect(terminalViewportClaimsSizing(true, true)).toBe(true);
    expect(terminalViewportClaimsSizing(false, true)).toBe(true);
    expect(terminalViewportClaimsSizing(false, false)).toBe(true);
    expect(terminalViewportClaimsSizing(true, false)).toBe(false);
  });
});

describe('focusYieldsToNewTerminal (HS2-FB4DKM)', () => {
  const body = {} as Element,
    doc = { body } as Document,
    held = (inside: string | undefined, isConnected = true) =>
      ({
        isConnected,
        closest: (selector: string) => (inside && selector.includes(inside) ? {} : null),
      }) as unknown as Element;
  it('yields from nothing, the body, a detached holder, or the creating Kerf PopupMenu or its items', () => {
    expect(focusYieldsToNewTerminal(null, doc)).toBe(true);
    expect(focusYieldsToNewTerminal(body, doc)).toBe(true);
    expect(focusYieldsToNewTerminal(held(undefined, false), doc)).toBe(true);
    for (const owner of ['[data-component="popup-menu"]', '[role="menu"]', '[role="menuitem"]'])
      expect(focusYieldsToNewTerminal(held(owner), doc)).toBe(true);
  });
  it('keeps focus in a real field the user moved to', () => {
    expect(focusYieldsToNewTerminal(held(undefined), doc)).toBe(false);
  });
});

describe('gesture-opened sizing claims (HS2-1YX5VS)', () => {
  it('records the mount time only while a user gesture is active', () => {
    expect(terminalGestureClaimAtMount({ userActivation: { isActive: true } }, 1_000)).toBe(1_000);
    expect(terminalGestureClaimAtMount({ userActivation: { isActive: false } }, 1_000)).toBeUndefined();
    // Browsers without the User Activation API, and the unit harness, never claim by gesture.
    expect(terminalGestureClaimAtMount({}, 1_000)).toBeUndefined();
    expect(terminalGestureClaimAtMount(undefined, 1_000)).toBeUndefined();
  });

  it('is due for an eligible claim inside the gesture window only', () => {
    expect(terminalGestureClaimDue(1_000, 1_000, true)).toBe(true);
    expect(terminalGestureClaimDue(1_000, 1_000 + TERMINAL_GESTURE_CLAIM_WINDOW_MS, true)).toBe(true);
    expect(terminalGestureClaimDue(1_000, 1_001 + TERMINAL_GESTURE_CLAIM_WINDOW_MS, true)).toBe(false);
    expect(terminalGestureClaimDue(1_000, 1_000, false)).toBe(false);
    expect(terminalGestureClaimDue(undefined, 1_000, true)).toBe(false);
  });
});

describe('terminal font family (HS2-4PBGKF)', () => {
  it('reaches Cascadia Mono before the generic monospace that is Consolas on Windows', () => {
    const faces = TERMINAL_FONT_FAMILY.split(',').map((face) => face.trim());
    expect(faces.at(-1)).toBe('monospace');
    expect(faces.indexOf('"Cascadia Mono"')).toBe(faces.length - 2);
    expect(faces.slice(0, 3)).toEqual(['ui-monospace', 'SFMono-Regular', 'Menlo']);
  });
});

describe('a ConPTY resize repaint (HS2-X4RZA7)', () => {
  // Bytes captured from ConPTY on Windows 11 ARM64: 60 lines printed at 80x24, then the repaint that
  // a resize to 45x60 produced. ConPTY repaints its old 24-row screen from the top row down.
  const printed = `\u001b[2J\u001b[H${Array.from({ length: 60 }, (_, index) => `replay line ${String(index).padStart(5, '0')}\r\n`).join('')}REPLAY-READY\r\n`;
  const repaint = [
    '\u001b[?25l\u001b[8;60;45t\u001b[H',
    ...Array.from({ length: 22 }, (_, index) => `replay line ${String(index + 38).padStart(5, '0')}\u001b[K\r\n`),
    'REPLAY-READY\u001b[K\r\n',
    '\u001b[K\r\n'.repeat(36),
    '\u001b[K\u001b[24;1H\u001b[?25h',
  ].join('');
  const history = async (windowsPty?: { backend: 'conpty' }) => {
    const terminal = new Terminal({ cols: 80, rows: 24, ...(windowsPty ? { windowsPty } : {}) });
    const write = (data: string) =>
      new Promise<void>((resolve) => {
        terminal.write(data, resolve);
      });
    await write(printed);
    terminal.resize(45, 60);
    await write(repaint);
    const buffer = terminal.buffer.active;
    const lines = Array.from({ length: buffer.length }, (_, index) => buffer.getLine(index)?.translateToString(true));
    terminal.dispose();
    return lines.flatMap((line) => (line?.startsWith('replay line ') === true ? [Number(line.slice(12))] : []));
  };

  it('keeps every history line once when the viewer grows its rows the way ConPTY does', async () => {
    expect(await history(terminalWindowsPty({ pty_size: { cols: 45, rows: 60 }, pty_backend: 'conpty' }))).toEqual(
      Array.from({ length: 60 }, (_, index) => index),
    );
  });

  it('loses the rows the repaint covers when the viewer pulls scrollback into its screen', async () => {
    const lines = await history();
    expect(lines).not.toContain(10);
    expect(lines.length).toBeLessThan(60);
  });
});

describe('mirroring the most recently active viewer (HS2-MYFVBA)', () => {
  it('mirrors only a frame that names another viewer as the driver', () => {
    expect(terminalMirrorsPty('me', 'other')).toBe(true);
    expect(terminalMirrorsPty('me', 'me')).toBe(false);
    // The spawn size and a held size are undriven: a lone viewer keeps its own fit.
    expect(terminalMirrorsPty('me', null)).toBe(false);
    expect(terminalMirrorsPty('me', undefined)).toBe(false);
    expect(terminalMirrorsPty('me', '')).toBe(false);
  });

  it('shows the PTY grid while mirroring and the own grid otherwise', () => {
    const own = { cols: 125, rows: 49 },
      pty = { cols: 179, rows: 56 };
    expect(terminalDisplayGrid(own, pty, true)).toEqual(pty);
    expect(terminalDisplayGrid(own, pty, false)).toEqual(own);
    // Before any size frame there is nothing to mirror.
    expect(terminalDisplayGrid(own, undefined, true)).toEqual(own);
    // A copy, so a later change to either input cannot move the emulator.
    expect(terminalDisplayGrid(own, pty, true)).not.toBe(pty);
  });

  it("keeps the phone's own 80xM rows while it shows a mirrored grid", () => {
    // 8x16 px cells; 390x700 px: 80 columns scale by 390/640, so 700 / (16 * 0.609375) = 71 rows.
    expect(terminalMobileOwnRows(80, 8, 16, 390, 700)).toBe(71);
    // The result does not depend on the mirrored grid, only on the cell size.
    expect(terminalMobileOwnRows(40, 8, 16, 390, 700)).toBe(35);
    const degenerate: Array<[number, number, number, number, number]> = [
      [80, 0, 16, 390, 700],
      [80, 8, 0, 390, 700],
      [80, 8, 16, 0, 700],
      [80, 8, 16, 390, 0],
      [80, Number.NaN, 16, 390, 700],
    ];
    for (const [cols, width, height, targetWidth, targetHeight] of degenerate)
      expect(terminalMobileOwnRows(cols, width, height, targetWidth, targetHeight)).toBe(1);
    expect(terminalMobileOwnRows(0, 8, 16, 390, 10)).toBeGreaterThanOrEqual(1);
  });
});
