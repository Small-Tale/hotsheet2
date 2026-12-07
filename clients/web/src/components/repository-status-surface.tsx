import { RepositoryStatusPopover } from './repository-status-popover';

type RepositoryStatusPopoverProps = Parameters<typeof RepositoryStatusPopover>[0];

export function RepositoryStatusSurface({ repository }: { repository?: RepositoryStatusPopoverProps }) {
  return repository ? <RepositoryStatusPopover {...repository} /> : null;
}
