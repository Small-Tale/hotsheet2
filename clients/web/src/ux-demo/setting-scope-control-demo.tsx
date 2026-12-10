import { CatalogExample } from '@kerfjs/ui/catalog';
import { Text } from '@kerfjs/ui/text';
import { signal } from 'kerfjs';

import type { SettingProvenance, SettingScope } from '../api';
import { SettingScopeControl } from '../components/setting-scope-control';
import { wireSettingScopeControls } from '../components/setting-scope-control-interactions';
import { planSettingScopeMove, planSettingScopeReset, settingScopeLabel } from '../setting-scopes';
import type { DemoModule } from './demo-module';

const MACHINE = 'studio-mac';

const provenance = (
  key: string,
  layers: Partial<SettingProvenance['layers']>,
  scopes: SettingScope[] = ['global', 'shared', 'local'],
): SettingProvenance => {
  const full = { global: null, shared: null, local: null, ...layers };
  const source = (['local', 'shared', 'global'] as const).find((scope) => full[scope] !== null) ?? null;
  return { key, scopes, default_scope: 'shared', effective: source ? full[source] : null, source, layers: full };
};

/** The interactive row's in-memory layers; moves and resets apply the production plans. */
const live = signal(provenance('auto_group_new_tickets', { shared: false, local: true })),
  event = signal('');

function apply(key: string, writes: { set?: SettingScope; unset?: SettingScope }) {
  const current = live.value;
  if (key !== current.key) return;
  const layers = { ...current.layers };
  if (writes.set) layers[writes.set] = current.effective ?? true;
  if (writes.unset) layers[writes.unset] = null;
  live.value = provenance(current.key, layers);
}

/** The settings scope chip (HS2-8D5S9E) in every state, with one interactive row. */
export function SettingScopeControlDemo() {
  return (
    <>
      <CatalogExample label="Interactive">
        <SettingScopeControl label="Group new tickets" machine={MACHINE} provenance={live.value} />
        {event.value ? (
          <Text tone="quiet" size="compact">
            {event.value}
          </Text>
        ) : undefined}
      </CatalogExample>
      <CatalogExample label="Shared with Project">
        <SettingScopeControl
          label="Trash retention"
          machine={MACHINE}
          provenance={provenance('trash_cleanup_days', { shared: 30 })}
        />
      </CatalogExample>
      <CatalogExample label="Overrides Shared with Project">
        <SettingScopeControl
          label="Group new tickets"
          machine={MACHINE}
          provenance={provenance('auto_group_new_tickets', { shared: true, local: false })}
        />
      </CatalogExample>
      <CatalogExample label="Inherited from All Projects">
        <SettingScopeControl
          label="Trash retention"
          machine={MACHINE}
          provenance={provenance('trash_cleanup_days', { global: 7 })}
        />
      </CatalogExample>
      <CatalogExample label="Built-in Default">
        <SettingScopeControl
          label="Trash retention"
          machine={MACHINE}
          provenance={provenance('trash_cleanup_days', {})}
        />
      </CatalogExample>
      <CatalogExample label="Shared-Only Setting">
        <SettingScopeControl
          label="Time zone"
          machine={MACHINE}
          provenance={provenance('time_zone', { shared: 'UTC' }, ['shared'])}
        />
      </CatalogExample>
      {/* HS2-BDW1BN: a personal setting offers only this machine or all its projects, never Shared. */}
      <CatalogExample label="This Machine or All Projects">
        <SettingScopeControl
          label="Use my global shell history"
          machine={MACHINE}
          provenance={{
            ...provenance('terminal.inherit_global_shell_history', { global: true }, ['global', 'local']),
            default_scope: 'local',
            built_in: false,
          }}
        />
      </CatalogExample>
      <CatalogExample label="Only on This Machine">
        <SettingScopeControl
          label="Automatic Decision"
          machine={MACHINE}
          provenance={{
            ...provenance('permissions.automation', { local: { action: 'deny', delayMs: 60_000 } }, ['local']),
            default_scope: 'local',
          }}
        />
      </CatalogExample>
      <CatalogExample label="Unknown Machine Name">
        <SettingScopeControl
          label="Group new tickets"
          provenance={provenance('auto_group_new_tickets', { local: true })}
        />
      </CatalogExample>
      <CatalogExample label="This Browser">
        <SettingScopeControl label="Theme" browser />
      </CatalogExample>
      <CatalogExample label="Saving">
        <SettingScopeControl
          label="Group new tickets"
          machine={MACHINE}
          disabled
          provenance={provenance('auto_group_new_tickets', { shared: true, local: false })}
        />
      </CatalogExample>
    </>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'setting-scope-control': {
      catalogExamples: true,
      Demo: SettingScopeControlDemo,
      reset: () => {
        live.value = provenance('auto_group_new_tickets', { shared: false, local: true });
        event.value = '';
      },
    },
  },
  wire: (root) =>
    wireSettingScopeControls(root, {
      move: (key, scope) => {
        apply(key, planSettingScopeMove(live.value, scope));
        event.value = `Stored in ${settingScopeLabel(scope, MACHINE)}.`;
      },
      reset: (key) => {
        apply(key, planSettingScopeReset(live.value));
        event.value = 'Reset.';
      },
    }),
};
