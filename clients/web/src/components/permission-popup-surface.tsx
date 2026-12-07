import { PermissionRequestPopup } from './permission-request-popup';

type PermissionPopupProps = Parameters<typeof PermissionRequestPopup>[0];

export function PermissionPopupSurface({ popup }: { popup?: PermissionPopupProps }) {
  return popup ? <PermissionRequestPopup {...popup} /> : null;
}
