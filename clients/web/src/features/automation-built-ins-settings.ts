import { signal } from 'kerfjs';

import type { AutomationBuiltInRule } from '../api';
import { errorText } from '../json-value';

/** One project's built-in rules as Settings › Automation shows them (HS2-FK6PBA). */
export interface AutomationBuiltInsView {
  /** Undefined until the first read answers. */
  rules?: readonly AutomationBuiltInRule[];
  /** A failed read's or write's message, shown with the last list. */
  error?: string;
  /** Whether the failure was a read (Retry reads again) or a write. */
  failed?: 'read' | 'write';
  /** A Turn On / Turn Off write is running. */
  saving?: boolean;
}

type ControllerProject = { id: string };

export interface AutomationBuiltInsSettingsDependencies<P extends ControllerProject> {
  project: () => P | undefined;
  read: (project: P) => Promise<readonly AutomationBuiltInRule[]>;
  /** Turn on exactly `enabled`; resolves to the server's list. */
  write: (project: P, enabled: readonly string[]) => Promise<readonly AutomationBuiltInRule[]>;
}

/** The ids a list turns on after turning `ids` on or off, in the list's own order. */
export function enabledBuiltIns(
  rules: readonly AutomationBuiltInRule[],
  ids: readonly string[],
  enabled: boolean,
): string[] {
  return rules.filter((rule) => (ids.includes(rule.id) ? enabled : rule.enabled)).map((rule) => rule.id);
}

/**
 * Project Settings › Automation's built-in rules (HS2-FK6PBA, `docs/39-automation-rules.md` §39.5): Turn On and
 * Turn Off write at once (`PUT /automation-built-ins` with every enabled id), one write after another.
 * Each read keeps only the newest answer for a project, and a read never replaces a list being written.
 */
export function createAutomationBuiltInsSettings<P extends ControllerProject>(
  dependencies: AutomationBuiltInsSettingsDependencies<P>,
) {
  const { project, read, write } = dependencies;
  const views = signal<Record<string, AutomationBuiltInsView>>({});
  const latestRead = new Map<string, number>();
  let writes = Promise.resolve();

  const view = (projectId: string): AutomationBuiltInsView => views.value[projectId] ?? {};
  function store(projectId: string, next: AutomationBuiltInsView): void {
    views.value = { ...views.value, [projectId]: next };
  }

  function refresh(current = project()): Promise<void> {
    if (!current) return Promise.resolve();
    const version = (latestRead.get(current.id) ?? 0) + 1;
    latestRead.set(current.id, version);
    return read(current)
      .then((rules) => {
        if (latestRead.get(current.id) !== version || view(current.id).saving) return;
        store(current.id, { rules });
      })
      .catch((reason: unknown) => {
        if (latestRead.get(current.id) !== version) return;
        store(current.id, { ...view(current.id), error: errorText(reason), failed: 'read' });
      });
  }

  /** Turn On / Turn Off from the selection menu (HS2-549969): one write after the others. */
  function setEnabled(ids: readonly string[], enabled: boolean): Promise<void> {
    const current = project();
    if (!current || !view(current.id).rules?.some((rule) => ids.includes(rule.id))) return Promise.resolve();
    const run = writes.then(async () => {
      const before = view(current.id).rules ?? [];
      // A read answering during the write must not replace the list being written.
      latestRead.set(current.id, (latestRead.get(current.id) ?? 0) + 1);
      store(current.id, {
        rules: before.map((rule) => (ids.includes(rule.id) ? { ...rule, enabled } : rule)),
        saving: true,
      });
      try {
        store(current.id, { rules: await write(current, enabledBuiltIns(before, ids, enabled)) });
      } catch (reason) {
        store(current.id, { rules: before, error: errorText(reason), failed: 'write' });
      }
    });
    writes = run;
    return run;
  }

  /** The built-in rule `id` of the current project, for Customize…. */
  function rule(id: string): AutomationBuiltInRule | undefined {
    const current = project();
    return current ? view(current.id).rules?.find((entry) => entry.id === id) : undefined;
  }

  function reset(): void {
    views.value = {};
    latestRead.clear();
  }

  return { views, view, refresh, setEnabled, rule, reset };
}

export type AutomationBuiltInsSettingsController = ReturnType<typeof createAutomationBuiltInsSettings>;
