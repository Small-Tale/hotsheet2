import './attachment-gallery.css';

import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Text } from '@kerfjs/ui/text';
import { Volume2, VolumeX } from 'lucide';

import { ATTACHMENTS_AND_GALLERY_ACTIONS } from '../interaction-attrs/attachments-and-gallery';

/**
 * The volume popup's content. Kerf `openAnchoredSurface({ tone: 'dark' })` owns the popup chrome
 * (KF-MN71AB); see `wireGalleryVolumeSurface` (HS2-HTRFDS).
 */
export function GalleryVolumePanel({ volume, muted }: { volume: number; muted: boolean }) {
  const silent = muted || volume === 0;
  return (
    <div class="attachment-gallery__volume-panel">
      <Text variant="span" size="compact">
        Volume
      </Text>
      <input
        type="range"
        name="gallery-volume"
        min="0"
        max="1"
        step="0.05"
        value={String(volume)}
        aria-label="Video volume"
      />
      <ListItem
        action={ATTACHMENTS_AND_GALLERY_ACTIONS.toggleGalleryMuted.value}
        label={silent ? 'Unmute' : 'Mute'}
        accessibleLabel={silent ? 'Unmute video' : 'Mute video'}
        icon={<LucideIcon icon={silent ? VolumeX : Volume2} name={silent ? 'volume-x' : 'volume-2'} />}
        density="compact"
      />
    </div>
  );
}
