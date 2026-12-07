import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';

import { TrashSettings } from '../components/trash-settings';
import type { DemoModule } from './demo-module';
import { resetTrashSettingsDemo, TRASH_DEMO_EXAMPLE, TRASH_DEMO_LEAVE, trashDemo } from './setup-settings-demo';

export function TrashSettingsDemo() {
  const state = trashDemo.value;
  return (
    <>
      <CatalogExample label="Default" rootAttributes={TRASH_DEMO_EXAMPLE('default')}>
        <TrashSettings {...state.default} />
      </CatalogExample>
      {/* An unapplied shorter window enables "Apply now" and previews the purge (HS2-KPD942). */}
      <CatalogExample label="Unapplied Change" rootAttributes={TRASH_DEMO_EXAMPLE('unapplied')}>
        <TrashSettings {...state.unapplied} />
      </CatalogExample>
      <CatalogExample label="Refused Apply" rootAttributes={TRASH_DEMO_EXAMPLE('refused')}>
        <TrashSettings {...state.refused} />
      </CatalogExample>
      {/* Leaving Lifecycle with an unapplied value asks to apply or revert it (HS2-F55956, HS2-WFFDAA). */}
      <CatalogExample
        label="Leaving with an Unapplied Change"
        note="Leave Lifecycle stands in for choosing another settings category or project tab."
        rootAttributes={TRASH_DEMO_EXAMPLE('leaving')}
      >
        <List gap="m">
          <TrashSettings {...state.leaving} />
          <Row gap="xs">
            <Button emphasis="secondary" type="button" action={TRASH_DEMO_LEAVE.value}>
              Leave Lifecycle
            </Button>
          </Row>
        </List>
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from setup-settings-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'trash-settings': { catalogExamples: true, Demo: TrashSettingsDemo, reset: resetTrashSettingsDemo },
  },
};
