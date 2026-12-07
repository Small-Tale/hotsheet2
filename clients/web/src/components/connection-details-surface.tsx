import { ConnectionDetailsDialog } from './connection-details-dialog';

type ConnectionDetailsDialogProps = Parameters<typeof ConnectionDetailsDialog>[0];

export function ConnectionDetailsSurface(props: ConnectionDetailsDialogProps) {
  return <ConnectionDetailsDialog {...props} />;
}
