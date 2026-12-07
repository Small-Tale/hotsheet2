import { AttachmentContextMenu } from './attachment-context-menu';
import type { AttachmentContextMenuProps } from './gallery-surface';

export function AttachmentContextMenuSurface({ menu }: { menu?: AttachmentContextMenuProps }) {
  return menu ? <AttachmentContextMenu {...menu} /> : null;
}
