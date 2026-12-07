import { CatalogExample } from '@kerfjs/ui/catalog';

import { NoteComposer } from '../components/note-composer';
import { noteComposerValue } from './content-components-demo';
import type { DemoModule } from './demo-module';

export function NoteComposerDemo() {
  return (
    <CatalogExample label="Interactive">
      <NoteComposer value={noteComposerValue.value} />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from content-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'note-composer': { catalogExamples: true, Demo: NoteComposerDemo },
  },
};
