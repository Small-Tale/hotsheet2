import { CatalogExample } from '@kerfjs/ui/catalog';

import { KeyboardSettings } from '../components/keyboard-settings';
import type { DemoModule } from './demo-module';

export function KeyboardSettingsDemo() {
  return (
    <CatalogExample label="Apple Keyboard">
      <KeyboardSettings overrides={{}} apple={true} />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from setup-settings-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'keyboard-settings': { catalogExamples: true, Demo: KeyboardSettingsDemo },
  },
};
