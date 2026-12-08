import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { wireDialogStack } from '@kerfjs/ui/surface-scaffold';
import { signal } from 'kerfjs';

import { TicketReaderLoading } from '../components/ticket-reader-loading';
import { type DemoModule, listen } from './demo-module';

const loadingReaderOpen = signal(true);

export function TicketReaderLoadingDemo() {
  return (
    <CatalogExample label="Loading" note="The reader while its ticket loads; Close cancels the open.">
      {loadingReaderOpen.value ? (
        <TicketReaderLoading slug="HS2-H892P1" projectName="Hot Sheet" />
      ) : (
        <Button type="button" action="reopen-loading-reader">
          Open Loading Reader
        </Button>
      )}
    </CatalogExample>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'ticket-reader-loading': {
      catalogExamples: true,
      Demo: TicketReaderLoadingDemo,
      reset: () => {
        loadingReaderOpen.value = true;
      },
    },
  },
  wire: () => {
    const onCloseRequest = (event: Event) => {
      if (event.target instanceof HTMLElement && event.target.matches('[data-reader-loading]'))
        loadingReaderOpen.value = false;
    };
    document.addEventListener('kui-request-close', onCloseRequest, true);
    const removers = [
      wireDialogStack(document.body),
      () => {
        document.removeEventListener('kui-request-close', onCloseRequest, true);
      },
      listen(document, 'click', (event) => {
        if (event.target instanceof Element && event.target.closest('[data-action="reopen-loading-reader"]'))
          loadingReaderOpen.value = true;
      }),
    ];
    return () => {
      for (const remove of removers) remove();
    };
  },
};
