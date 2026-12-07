import type { SafeHtml } from 'kerfjs';

export function ReaderLayersSurface({ layers }: { layers: readonly SafeHtml[] }) {
  return <>{layers}</>;
}
