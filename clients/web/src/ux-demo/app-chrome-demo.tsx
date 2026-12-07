import { CatalogExample } from '@kerfjs/ui/catalog';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { AppError } from '../components/app-error';
import type { DemoModule } from './demo-module';

export const appErrorDemoVisible = signal(true);

export function AppErrorDemo() {
  return (
    <CatalogExample label="Interactive">
      <button type="button" data-app-error-demo-show>
        Show Error
      </button>
      {appErrorDemoVisible.value && <AppError message="The project could not be opened. Try again." />}
    </CatalogExample>
  );
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireAppChromeDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  demoListeners.add(
    delegate(root, 'click', '[data-app-error-demo-show]', () => {
      appErrorDemoVisible.value = true;
    }),
  );
  demoListeners.add(
    delegate(root, 'click', '[data-component="app-error"] [data-action="dismiss-app-error"]', () => {
      appErrorDemoVisible.value = false;
    }),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The app error's catalog entry (HS2-HMVBZW); the other chrome entries have their own modules (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: {
    'app-error': { catalogExamples: true, Demo: AppErrorDemo },
  },
  wire: wireAppChromeDemo,
};
