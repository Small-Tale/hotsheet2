import { CatalogExample } from '@kerfjs/ui/catalog';

import { FixedAspectTerminalCard } from '../components/fixed-aspect-terminal-card';
import type { DemoModule } from './demo-module';

export function FixedAspectTerminalCardDemo() {
  const session = {
    id: 'shell',
    projectId: 'demo',
    projectName: 'Demo project',
    title: 'Development',
    alive: true,
    busy: true,
    cwd: '/work/demo',
    progress: 68,
    scrollback: 'GNU nano 8.4\n80 columns × 24 rows\n^X Exit',
  };
  return (
    <>
      <CatalogExample label="Grid Preview" viewport={{ width: 'text', surface: 'lowered' }}>
        <FixedAspectTerminalCard session={session} fit="aspect" />
      </CatalogExample>
      <CatalogExample label="Magnified Interactive" viewport={{ width: 'full', surface: 'lowered' }}>
        <FixedAspectTerminalCard session={session} mode="magnified" fit="aspect" />
      </CatalogExample>
      <CatalogExample label="Magnified, Touch-First Desktop" viewport={{ width: 'full', surface: 'lowered' }}>
        <FixedAspectTerminalCard session={session} mode="magnified" fit="aspect" touchClipboard />
      </CatalogExample>
      <CatalogExample label="Magnified Phone Toolbar" viewport={{ width: 'compact', surface: 'lowered' }}>
        <FixedAspectTerminalCard
          session={session}
          mode="magnified"
          fit="aspect"
          mobile={{ viewport: { left: 0, top: 0, width: 390, height: 844 }, keyboardVisible: false, columns: 60 }}
        />
      </CatalogExample>
      <CatalogExample label="Magnified Phone, Keyboard Presented" viewport={{ width: 'compact', surface: 'lowered' }}>
        <FixedAspectTerminalCard
          session={session}
          mode="magnified"
          fit="aspect"
          mobile={{ viewport: { left: 0, top: 0, width: 390, height: 500 }, keyboardVisible: true, columns: 60 }}
        />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from terminal-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'fixed-aspect-terminal-card': { catalogExamples: true, Demo: FixedAspectTerminalCardDemo },
  },
};
