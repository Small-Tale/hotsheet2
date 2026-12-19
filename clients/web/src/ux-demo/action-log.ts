import { delegateCapture, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { onDemoSelected } from './components/demo-state';
import { DEMO_ACTIONS } from './demo-actions';

/**
 * The catalog's visible action log (HS2-89692E, docs/ux-components.md §10): every `data-action` a
 * reviewer clicks inside the selected entry's specimens, and every change of that entry's `DemoEvent`
 * report, newest first. A `DemoEvent` shows only its latest report; the log keeps the sequence, so
 * repeated and interleaved actions stay visible. Selecting an entry or choosing Reset clears it.
 */
export type ActionLogKind = 'action' | 'report';

export interface ActionLogEntry {
  readonly sequence: number;
  readonly kind: ActionLogKind;
  readonly text: string;
}

export const ACTION_LOG_LIMIT = 50;
/** App-owned marker on the selected entry's example stack: clicks inside it are logged. */
export const DEMO_STAGE_ATTRIBUTE = 'data-demo-stage';
const REPORT_SELECTOR = '[data-demo-event]';
const LABEL_LIMIT = 60;

export const actionLog = signal<readonly ActionLogEntry[]>([]);
/** The log's Disclosure `data-action`; its native `toggle` drives `actionLogOpen`. */
export const ACTION_LOG_TOGGLE_ACTION = 'toggle-action-log';
/** Whether the reviewer opened the log. It starts closed so a closed log renders no entry text that would
 * repeat a report beside the report itself (HS2-ADB6HX); it stays open across entries until closed. */
export const actionLogOpen = signal(false);

export function resetActionLog(): void {
  actionLog.value = [];
}

export function resetActionLogOpen(): void {
  actionLogOpen.value = false;
}

/** Collapse whitespace (including the empty report's no-break space) so blank reports read as blank. */
export function normalizedText(text: string | null | undefined): string {
  return (text ?? '').replace(/\s+/g, ' ').trim();
}

/** Prepend one entry, numbering it after the newest, and keep at most `limit` entries. */
export function appendActionLogEntries(
  log: readonly ActionLogEntry[],
  additions: readonly { kind: ActionLogKind; text: string }[],
  limit: number = ACTION_LOG_LIMIT,
): readonly ActionLogEntry[] {
  let next = log;
  for (const { kind, text } of additions) {
    const normalized = normalizedText(text);
    if (!normalized) continue;
    next = [{ sequence: (next[0]?.sequence ?? 0) + 1, kind, text: normalized }, ...next];
  }
  return next.length > limit ? next.slice(0, limit) : next;
}

/** Name a clicked action by its accessible name or visible text, followed by its `data-action` hook. */
export function describeDemoAction(element: Element): string {
  const action = element.getAttribute('data-action') ?? '';
  const name = normalizedText(element.getAttribute('aria-label') ?? element.textContent);
  const label = name.length > LABEL_LIMIT ? `${name.slice(0, LABEL_LIMIT - 1)}…` : name;
  if (!label || label === action) return action;
  return action ? `${label} (${action})` : label;
}

/** The reports a mutation touched: the report it changed, and any report inside nodes it added. */
function touchedReports(records: readonly MutationRecord[]): Set<Element> {
  const reports = new Set<Element>();
  for (const record of records) {
    const target = record.target instanceof Element ? record.target : record.target.parentElement;
    const report = target?.closest(REPORT_SELECTOR);
    if (report) reports.add(report);
    for (const added of record.addedNodes) {
      if (!(added instanceof Element)) continue;
      if (added.matches(REPORT_SELECTOR)) reports.add(added);
      for (const nested of added.querySelectorAll(REPORT_SELECTOR)) reports.add(nested);
    }
  }
  return reports;
}

/**
 * Install the log's listeners on the catalog root and return their disposer. Entries are buffered and
 * written after the triggering event finishes dispatching, so the log's own render never morphs the
 * catalog while a demo's handlers (or a control's default action) are still running.
 */
export function wireActionLog(root: HTMLElement): () => void {
  const listeners = createScope();
  const reports = new WeakMap<Element, string>();
  let pending: { kind: ActionLogKind; text: string }[] = [];
  let quiet = false;
  let flushTimer: number | undefined;

  const baseline = () => {
    for (const report of root.querySelectorAll(REPORT_SELECTOR))
      reports.set(report, normalizedText(report.textContent));
  };
  const observer = new MutationObserver((records) => {
    if (quiet) return;
    for (const report of touchedReports(records)) {
      const text = normalizedText(report.textContent);
      const previous = reports.get(report);
      reports.set(report, text);
      // A report seen for the first time is the entry's initial state, not something a reviewer did.
      if (previous !== undefined && previous !== text) pending.push({ kind: 'report', text });
    }
    schedule();
  });
  const flush = () => {
    flushTimer = undefined;
    if (quiet) {
      observer.takeRecords();
      pending = [];
      baseline();
      resetActionLog();
      quiet = false;
      return;
    }
    if (pending.length === 0) return;
    const additions = pending;
    pending = [];
    actionLog.value = appendActionLogEntries(actionLog.value, additions);
  };
  function schedule(): void {
    if (flushTimer === undefined && (quiet || pending.length > 0)) flushTimer = window.setTimeout(flush, 0);
  }
  /** Selection and Reset replace the entry's state: start a fresh log once their render settles. */
  const restart = () => {
    quiet = true;
    pending = [];
    schedule();
  };

  baseline();
  observer.observe(root, { subtree: true, childList: true, characterData: true });
  listeners.add(() => {
    observer.disconnect();
    if (flushTimer !== undefined) window.clearTimeout(flushTimer);
  });
  listeners.add(
    delegateCapture(root, 'click', `[${DEMO_STAGE_ATTRIBUTE}] [data-action]`, (_event, target) => {
      // The log's own disclosure is catalog chrome, not a mock action.
      if (quiet || target.closest('[data-action-log]')) return;
      pending.push({ kind: 'action', text: describeDemoAction(target) });
      schedule();
    }),
  );
  listeners.add(delegateCapture(root, 'click', DEMO_ACTIONS.resetSettings.selector, restart));
  listeners.add(
    delegateCapture(root, 'toggle', `[data-action="${ACTION_LOG_TOGGLE_ACTION}"]`, (_event, details) => {
      const open = (details as HTMLDetailsElement).open;
      if (actionLogOpen.value !== open) actionLogOpen.value = open;
    }),
  );
  listeners.add(onDemoSelected(restart));
  return () => {
    listeners.dispose();
  };
}
