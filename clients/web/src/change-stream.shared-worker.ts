import { createChangeStreamSharedHub } from './change-stream-shared-hub';

const hub = createChangeStreamSharedHub();
const scope = self as unknown as {
  addEventListener(type: 'connect', listener: (event: MessageEvent) => void): void;
};

scope.addEventListener('connect', (event) => {
  const [port] = event.ports;
  if (port) hub.connect(port);
});
setInterval(() => {
  hub.sweep();
}, 30_000);
