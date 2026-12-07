import type { AttachmentContextMenu } from './attachment-context-menu';
import { AttachmentContextMenuSurface } from './attachment-context-menu-surface';
import { AttachmentGallery } from './attachment-gallery';

export type AttachmentContextMenuProps = Parameters<typeof AttachmentContextMenu>[0];

type AttachmentGalleryProps = Parameters<typeof AttachmentGallery>[0];

export function GallerySurface({
  gallery,
  menu,
}: {
  gallery?: AttachmentGalleryProps;
  menu?: AttachmentContextMenuProps;
}) {
  return gallery ? <AttachmentGallery {...gallery} overlay={<AttachmentContextMenuSurface menu={menu} />} /> : null;
}
