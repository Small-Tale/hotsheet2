import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { REMOTE_CHANGE_ACTIONS, REMOTE_CHANGE_TARGETS } from '../interaction-attrs/remote-change';
import type { RemoteChangeDialogKind } from '../remote-change-model';
import type { RemoteChangeBindingKey } from '../remote-change-response-schema';

/** What Project Settings › Remote changes does for each action (HS2-9DHKTF). */
export interface RemoteChangeSettingsBindings {
  open(kind: RemoteChangeDialogKind, connection?: string): void;
  test(id: string): void;
  remove(id: string): void;
  unbind(key: RemoteChangeBindingKey): void;
  /** Service or Source changed: keep the dialog's typed fields while it swaps or prefills fields. */
  changeDraft(form: FormData): void;
  submit(form: FormData): void;
  cancel(): void;
  retry(): void;
}

function connectionOf(target: Element): string | undefined {
  return target.closest<HTMLElement>('[data-remote-change-connection]')?.dataset.remoteChangeConnection;
}

function bindingOf(target: Element): RemoteChangeBindingKey | undefined {
  const item = target.closest<HTMLElement>('[data-remote-change-source]');
  const {
    remoteChangeSource: source,
    remoteChangeConnection: connection,
    remoteChangeChannel: channel,
  } = item?.dataset ?? {};
  return source && connection && channel ? { source, connection, channel } : undefined;
}

/**
 * Wire Project Settings › Remote changes (HS2-9DHKTF): Add Connection…, Bind Source…, each row's "…"
 * menu, and the dialog. Shared by the app and its UX demo; returns a disposer.
 */
export function wireRemoteChangeSettings(root: HTMLElement, bindings: RemoteChangeSettingsBindings): () => void {
  const lifetime = createScope();
  const click = (selector: string, run: (target: Element) => void) => {
    lifetime.add(
      delegate(root, 'click', selector, (_event, target) => {
        run(target);
      }),
    );
  };
  const connection = (selector: string, run: (id: string) => void) => {
    click(selector, (target) => {
      const id = connectionOf(target);
      if (id) run(id);
    });
  };
  click(REMOTE_CHANGE_ACTIONS.addRemoteChangeConnection.selector, () => {
    bindings.open('add');
  });
  click(REMOTE_CHANGE_ACTIONS.bindRemoteChangeSource.selector, () => {
    bindings.open('bind');
  });
  connection(REMOTE_CHANGE_ACTIONS.testRemoteChangeConnection.selector, (id) => {
    bindings.test(id);
  });
  connection(REMOTE_CHANGE_ACTIONS.storeRemoteChangeCredential.selector, (id) => {
    bindings.open('credential', id);
  });
  connection(REMOTE_CHANGE_ACTIONS.removeRemoteChangeConnection.selector, (id) => {
    bindings.remove(id);
  });
  click(REMOTE_CHANGE_ACTIONS.unbindRemoteChangeSource.selector, (target) => {
    const key = bindingOf(target);
    if (key) bindings.unbind(key);
  });
  click(REMOTE_CHANGE_ACTIONS.cancelRemoteChangeDialog.selector, () => {
    bindings.cancel();
  });
  click(REMOTE_CHANGE_ACTIONS.retryRemoteChange.selector, () => {
    bindings.retry();
  });
  for (const field of [REMOTE_CHANGE_TARGETS.plugin, REMOTE_CHANGE_TARGETS.source]) {
    lifetime.add(
      delegate(root, 'change', field.selector, (_event, target) => {
        const form = target.closest('form');
        if (form) bindings.changeDraft(new FormData(form));
      }),
    );
  }
  lifetime.add(
    delegate(root, 'submit', REMOTE_CHANGE_ACTIONS.submitRemoteChangeDialog.selector, (event, target) => {
      event.preventDefault();
      bindings.submit(new FormData(target as HTMLFormElement));
    }),
  );
  lifetime.add(
    delegate(root, 'kui-request-close', REMOTE_CHANGE_TARGETS.dialog.selector, (event, target) => {
      if (event.target !== target) return;
      bindings.cancel();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
