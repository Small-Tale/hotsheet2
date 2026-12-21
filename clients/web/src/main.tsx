import '@kerfjs/ui/select/register';
import '@kerfjs/ui/popup-menu/register';
// DialogSurface close requests and chrome measurement, from the browser entry only: the register
// touches the document as it loads (Kerf UI 5.0.0-beta.106), which node-environment unit tests lack.
import '@kerfjs/ui/surface-scaffold/register';
import '@awesome.me/webawesome/dist/components/button/button.js';
import '@awesome.me/webawesome/dist/components/qr-code/qr-code.js';
import '@awesome.me/webawesome/dist/components/dialog/dialog.js';
// Kerf's foundation owns the canonical --kui-space-* scale and typography tokens (HS2-0HT772).
import '@kerfjs/ui/foundation.css';
import '@kerfjs/ui/webawesome.css';
import './hot-sheet-tokens.css';
import './style.css';

import { wirePinnablePopover } from '@kerfjs/ui/surface-scaffold';
import { wireChoiceChips } from '@kerfjs/ui/wire-choice-chips';
import { wireColumnTracks } from '@kerfjs/ui/wire-column-tracks';
import { wireCornerStatus } from '@kerfjs/ui/wire-corner-status';
import { wireForms } from '@kerfjs/ui/wire-forms';
import { wireOverlaySheets } from '@kerfjs/ui/wire-overlay-sheets';
import { wireResizableRegions } from '@kerfjs/ui/wire-resizable-regions';
import { wireScrollDividers } from '@kerfjs/ui/wire-scroll-dividers';
import { wireTextFields } from '@kerfjs/ui/wire-text-fields';

import { startHotSheetWebClient } from './app/runtime';
import { captureBootFailures } from './boot-failure';
import { TERMINAL_VISIBILITY_SCROLL_TARGET } from './components/terminal-visibility-dialog';
import { installDesktopClose } from './desktop-close';
import { initializeDesktopStorage } from './desktop-storage';
import { installDocumentScrollRestore } from './document-scroll-restore';
import { isUxDemoPath } from './host-features';
import { watchServerStartPhases } from './launch-screen';
import { ensureRemoteBrowserSession } from './remote-browser-session';
import { regionCommitRoutes } from './resizable-region-commits';
import { bootUxDemo } from './ux-demo-entry';

// At `/ux-demo` the entry loads the catalog chunk instead of starting the app (HS2-EF4BGZ).
// Other routes start the app without loading that chunk. The catalog also imports from the entry
// chunk, so starting it asynchronously here avoids a circular wait in this module's top-level
// await (HS2-ZF70Y9).
if (isUxDemoPath(window.location.pathname)) void bootUxDemo(document);
else {
  // A start that fails before the first render shows a failure screen with Reload, never a blank or
  // stuck window; this takes over from index.html's inline boot guard (HS2-C10P75).
  const bootFailures = captureBootFailures(window);
  // A fresh launch can wait here for the host to start its server; the launch screen follows the
  // bridge's real start phases until the first mount replaces it (HS2-EXADES, HS2-BMZV1D).
  const launchWatch = new AbortController();
  void watchServerStartPhases(document, { signal: launchWatch.signal });
  try {
    const remoteBrowser = await ensureRemoteBrowserSession();
    // The release shell marks this window; ordinary browser and Vite sessions keep their own storage.
    const desktopStorage =
      !remoteBrowser && '__HOTSHEET_DESKTOP_STORAGE__' in window ? await initializeDesktopStorage() : undefined;
    const { appRoot } = await startHotSheetWebClient({ desktopStorage });
    if (desktopStorage) installDesktopClose(desktopStorage);
    // iOS keyboard scrolls of the clipped app root are not user-recoverable; undo them on dismissal (HS2-BCA512).
    installDocumentScrollRestore(window);
    // Kerf panes, NavStacks, TabScaffolds, and TabBar strips draw their chrome dividers only while content
    // scrolls beneath them; one page-lifetime instance at the application root (HS2-TAZJ0V, HS2-TF76Z2).
    void wireScrollDividers(appRoot, { targets: [TERMINAL_VISIBILITY_SCROLL_TARGET] });
    void wireColumnTracks(appRoot);
    // Opens the corner loading status in the top layer whenever it renders (KF-PZCPHQ, HS2-5C4Y5Q).
    void wireCornerStatus(appRoot);
    // SplitView's wiring contract (HS2-3B8345) and every standalone ResizableRegion, one delegated root
    // wiring that routes each commit to its owner by region id (the docked announcer, HS2-BS0XFK).
    void wireResizableRegions(appRoot, { onCommit: regionCommitRoutes.commit });
    // ChoiceChips' documented wiring (Kerf beta.106): a `multiple: true` group's listbox selection. The
    // app's multi-choice groups are `multiple: 'toggle'` checkboxes today, which need none (HS2-BH7NZ4).
    void wireChoiceChips(appRoot);
    // The clearable permission-rules search emits native input/change after Clear (HS2-CQ1TZN).
    void wireTextFields(appRoot);
    // Kerf Form's required wiring (beta.124, KF-JPE38T): a Form submission never navigates the page.
    void wireForms(appRoot);
    // Kerf's surface-scaffold wiring contract also covers resizable sheets and pinnable overlays.
    void wireOverlaySheets(appRoot);
    for (const surface of appRoot.querySelectorAll<HTMLElement>('[data-component="pinnable-popover-surface"]'))
      void wirePinnablePopover(surface);
    bootFailures.dispose();
  } catch (error) {
    bootFailures.fail(error);
  } finally {
    launchWatch.abort();
  }
}
