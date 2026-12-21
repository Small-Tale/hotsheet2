/**
 * The host's paired and pending browser devices as `/remote-auth/owner` reports them (HS2-DXM0YN,
 * docs/contracts/v1/openapi.yaml `RemoteDeviceList`). Parsed explicitly so a changed server answer
 * fails here, not at a later property read.
 */

export type RemoteDeviceRole = 'read_only' | 'read_write';

export interface RemoteDevice {
  id: string;
  label: string;
  role: RemoteDeviceRole;
  /** May manage other devices. */
  admin: boolean;
  /** Host-trusted: the owner's own browser (HS2-85W6BE). */
  local: boolean;
  origin: string;
  created_at: number;
  last_used_at: number;
  /** The absolute end: 90 days after `renewed_at` (HS2-4B0KSD). */
  expires_at: number;
  /** Approval or the last renewal; reminders count from it. */
  renewed_at: number;
  /** When 30 days without use run out. */
  idle_expires_at: number;
  /** The device asked to be renewed and the host has not yet. */
  renewal_requested_at: number | null;
  /** The latest reminder day reached when the host answered. */
  reminder_day: number | null;
  /** Expired by either clock; renewal restores it in place. */
  expired: boolean;
}

export interface RemotePendingDevice {
  id: string;
  label: string;
  origin: string;
  created_at: number;
  expires_at: number;
  /** Approved but not yet redeemed by its browser. */
  approved: boolean;
}

export interface RemoteDeviceList {
  server_id: string;
  revision: number;
  pair_ttl_seconds: number;
  /** Who is looking: the trusted host (no device id) or one admin session. */
  manager: { device_id?: string; local: boolean };
  devices: RemoteDevice[];
  pending: RemotePendingDevice[];
  /** HS2-MSXYJN: unrevoked mTLS device certificates; absent on a host without mTLS. */
  certificates?: ClientCertificate[];
  /** HS2-MSXYJN: the host's own mTLS certificate; absent on a host without mTLS. */
  host_certificate?: HostCertificate;
  /** HS2-KQ8NEP: concrete SANs and the latest secret-free enrollment state, host access only. */
  enrollment_hosts?: string[];
  enrollment_epoch?: string;
  enrollment?: DeviceEnrollment;
  enrollment_history?: DeviceEnrollment[];
}

export type EnrollmentPhase = 'ready' | 'redeeming' | 'downloaded' | 'expired' | 'cancelled' | 'failed';

export interface DeviceEnrollment {
  id: string;
  name: string;
  role: RemoteDeviceRole;
  host: string;
  expires_at: number;
  phase: EnrollmentPhase;
}

/** Returned only once by the authorized start request. Never part of the list or event. */
export interface StartedEnrollment extends DeviceEnrollment {
  url: string;
  passphrase: string;
  ca_fingerprint: string;
  epoch: string;
  revision: number;
}

/** Where a certificate stands (HS2-MSXYJN, docs/08 §8.2.2). */
export type CertificateState =
  'ok' | 'reminder' | 'renewal_requested' | 'awaiting_device' | 'export_needed' | 'expired' | 'revoked';

/** One mTLS device certificate this host issued, read from its PEM (never its key). */
export interface ClientCertificate {
  name: string;
  fingerprint: string;
  /** Explicit role; null while the host has no ACL, where CA membership allows changes. */
  role: RemoteDeviceRole | 'deny' | null;
  issued_at: number;
  expires_at: number;
  state: CertificateState;
  /** The latest reminder reached, as days left before expiry. */
  reminder_days_left: number | null;
  renewal_requested_at: number | null;
  /** The host approved a renewal the device has not started using yet. */
  renewal_approved_at: number | null;
  /** HS2-6GZ1XX: the host downloaded (exported) that renewal once; the device imports it next. */
  renewal_exported_at: number | null;
}

/** The host's own (server) mTLS certificate. */
export interface HostCertificate {
  fingerprint: string;
  issued_at: number;
  expires_at: number;
  state: CertificateState;
  reminder_days_left: number | null;
}

/** A partial change to a paired device; omitted values stay. */
export interface RemoteDeviceChange {
  role?: RemoteDeviceRole;
  admin?: boolean;
  local?: boolean;
}

class RemoteDeviceListError extends Error {
  constructor(what: string) {
    super(`The host returned an invalid device list (${what}).`);
    this.name = 'RemoteDeviceListError';
  }
}

const record = (value: unknown, what: string): Record<string, unknown> => {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) throw new RemoteDeviceListError(what);
  return value as Record<string, unknown>;
};
const text = (value: Record<string, unknown>, key: string, what: string): string => {
  const field = value[key];
  if (typeof field !== 'string') throw new RemoteDeviceListError(`${what}.${key}`);
  return field;
};
const number = (value: Record<string, unknown>, key: string, what: string): number => {
  const field = value[key];
  if (typeof field !== 'number' || !Number.isFinite(field)) throw new RemoteDeviceListError(`${what}.${key}`);
  return field;
};
const optionalNumber = (value: Record<string, unknown>, key: string, what: string): number | undefined =>
  value[key] === undefined || value[key] === null ? undefined : number(value, key, what);
const flag = (value: Record<string, unknown>, key: string, what: string): boolean => {
  const field = value[key];
  if (typeof field !== 'boolean') throw new RemoteDeviceListError(`${what}.${key}`);
  return field;
};
const role = (value: Record<string, unknown>, what: string): RemoteDeviceRole => {
  const field = value.role;
  if (field !== 'read_only' && field !== 'read_write') throw new RemoteDeviceListError(`${what}.role`);
  return field;
};
const CERTIFICATE_STATES: readonly CertificateState[] = [
  'ok',
  'reminder',
  'renewal_requested',
  'awaiting_device',
  'export_needed',
  'expired',
  'revoked',
];
const certificateState = (value: Record<string, unknown>, what: string): CertificateState => {
  const field = value.state;
  if (typeof field !== 'string' || !CERTIFICATE_STATES.includes(field as CertificateState))
    throw new RemoteDeviceListError(`${what}.state`);
  return field as CertificateState;
};
const optionalRole = (value: Record<string, unknown>, what: string): RemoteDeviceRole | 'deny' | null => {
  const field = value.role;
  if (field === null || field === undefined) return null;
  if (field === 'deny') return 'deny';
  return role(value, what);
};
const list = (value: Record<string, unknown>, key: string): unknown[] => {
  const field = value[key];
  if (!Array.isArray(field)) throw new RemoteDeviceListError(key);
  return field;
};

const ENROLLMENT_PHASES: readonly EnrollmentPhase[] = [
  'ready',
  'redeeming',
  'downloaded',
  'expired',
  'cancelled',
  'failed',
];

function parseEnrollment(value: unknown): DeviceEnrollment {
  const entry = record(value, 'enrollment'),
    phase = entry.phase;
  if (typeof phase !== 'string' || !ENROLLMENT_PHASES.includes(phase as EnrollmentPhase))
    throw new RemoteDeviceListError('enrollment.phase');
  return {
    id: text(entry, 'id', 'enrollment'),
    name: text(entry, 'name', 'enrollment'),
    role: role(entry, 'enrollment'),
    host: text(entry, 'host', 'enrollment'),
    expires_at: number(entry, 'expires_at', 'enrollment'),
    phase: phase as EnrollmentPhase,
  };
}

export function parseStartedEnrollment(value: unknown): StartedEnrollment {
  const entry = record(value, 'enrollment'),
    view = parseEnrollment(entry),
    url = text(entry, 'url', 'enrollment'),
    passphrase = text(entry, 'passphrase', 'enrollment'),
    ca_fingerprint = text(entry, 'ca_fingerprint', 'enrollment');
  // Refuse malformed data without putting private values in errors or toasts.
  const parsed = URL.canParse(url) ? new URL(url) : undefined;
  if (
    view.phase !== 'ready' ||
    !parsed ||
    parsed.protocol !== 'https:' ||
    parsed.username ||
    parsed.password ||
    !parsed.port ||
    parsed.search ||
    !/^\/enroll\/[A-Za-z0-9_-]{43}$/.test(parsed.pathname) ||
    !/^[a-f0-9]{64}$/.test(ca_fingerprint) ||
    parsed.hash !== `#ca-sha256=${ca_fingerprint}` ||
    parsed.hostname.replace(/^\[|\]$/g, '') !== view.host ||
    !passphrase
  )
    throw new RemoteDeviceListError('enrollment response');
  return {
    ...view,
    url,
    passphrase,
    ca_fingerprint,
    epoch: text(entry, 'epoch', 'enrollment'),
    revision: number(entry, 'revision', 'enrollment'),
  };
}

export function parseRemoteDeviceList(value: unknown): RemoteDeviceList {
  const body = record(value, 'body'),
    manager = record(body.manager, 'manager'),
    deviceId = manager.device_id;
  if (deviceId !== undefined && typeof deviceId !== 'string') throw new RemoteDeviceListError('manager.device_id');
  return {
    server_id: text(body, 'server_id', 'body'),
    revision: number(body, 'revision', 'body'),
    pair_ttl_seconds: number(body, 'pair_ttl_seconds', 'body'),
    manager: { ...(deviceId === undefined ? {} : { device_id: deviceId }), local: flag(manager, 'local', 'manager') },
    devices: list(body, 'devices').map((item, index) => {
      const what = `devices[${index}]`,
        entry = record(item, what);
      return {
        id: text(entry, 'id', what),
        label: text(entry, 'label', what),
        role: role(entry, what),
        admin: flag(entry, 'admin', what),
        local: flag(entry, 'local', what),
        origin: text(entry, 'origin', what),
        created_at: number(entry, 'created_at', what),
        last_used_at: number(entry, 'last_used_at', what),
        expires_at: number(entry, 'expires_at', what),
        // HS2-4B0KSD lifetime fields; a host from before them counts from approval.
        renewed_at: optionalNumber(entry, 'renewed_at', what) ?? number(entry, 'created_at', what),
        idle_expires_at: optionalNumber(entry, 'idle_expires_at', what) ?? number(entry, 'expires_at', what),
        renewal_requested_at: optionalNumber(entry, 'renewal_requested_at', what) ?? null,
        reminder_day: optionalNumber(entry, 'reminder_day', what) ?? null,
        expired: entry.expired === undefined ? false : flag(entry, 'expired', what),
      };
    }),
    ...(body.certificates === undefined || body.certificates === null
      ? {}
      : {
          certificates: list(body, 'certificates').map((item, index) => {
            const what = `certificates[${index}]`,
              entry = record(item, what);
            return {
              name: text(entry, 'name', what),
              fingerprint: text(entry, 'fingerprint', what),
              role: optionalRole(entry, what),
              issued_at: number(entry, 'issued_at', what),
              expires_at: number(entry, 'expires_at', what),
              state: certificateState(entry, what),
              reminder_days_left: optionalNumber(entry, 'reminder_days_left', what) ?? null,
              renewal_requested_at: optionalNumber(entry, 'renewal_requested_at', what) ?? null,
              renewal_approved_at: optionalNumber(entry, 'renewal_approved_at', what) ?? null,
              // HS2-6GZ1XX; a host from before it never exports from here.
              renewal_exported_at: optionalNumber(entry, 'renewal_exported_at', what) ?? null,
            };
          }),
        }),
    ...(body.host_certificate === undefined || body.host_certificate === null
      ? {}
      : {
          host_certificate: (() => {
            const entry = record(body.host_certificate, 'host_certificate');
            return {
              fingerprint: text(entry, 'fingerprint', 'host_certificate'),
              issued_at: number(entry, 'issued_at', 'host_certificate'),
              expires_at: number(entry, 'expires_at', 'host_certificate'),
              state: certificateState(entry, 'host_certificate'),
              reminder_days_left: optionalNumber(entry, 'reminder_days_left', 'host_certificate') ?? null,
            };
          })(),
        }),
    ...(body.enrollment_hosts === undefined
      ? {}
      : {
          enrollment_hosts: list(body, 'enrollment_hosts').map((host) => {
            if (typeof host !== 'string' || !host) throw new RemoteDeviceListError('enrollment_hosts');
            return host;
          }),
        }),
    ...(body.enrollment_epoch === undefined ? {} : { enrollment_epoch: text(body, 'enrollment_epoch', 'body') }),
    ...(body.enrollment === undefined ? {} : { enrollment: parseEnrollment(body.enrollment) }),
    ...(body.enrollment_history === undefined
      ? {}
      : { enrollment_history: list(body, 'enrollment_history').map(parseEnrollment) }),
    pending: list(body, 'pending').map((item, index) => {
      const what = `pending[${index}]`,
        entry = record(item, what);
      return {
        id: text(entry, 'id', what),
        label: text(entry, 'label', what),
        origin: text(entry, 'origin', what),
        created_at: number(entry, 'created_at', what),
        expires_at: number(entry, 'expires_at', what),
        approved: flag(entry, 'approved', what),
      };
    }),
  };
}

/** The description line of a paired device row: its access, then when it was last used. The origin
 * stays out of the line so a narrow row keeps the access visible. */
export function remoteDeviceSummary(device: RemoteDevice, formatTime: (seconds: number) => string): string {
  const access = [
    device.role === 'read_write' ? 'Read-write' : 'Read-only',
    ...(device.admin ? ['administrator'] : []),
    ...(device.local ? ['host access'] : []),
  ].join(', ');
  return `${access} · last used ${formatTime(device.last_used_at)} · ${remoteDeviceLifetime(device, formatTime)}`;
}

/** The lifetime state a paired device row shows (HS2-4B0KSD): expired, asking for renewal, inside its
 * reminder days, or fine. */
export type RemoteDeviceLifetimeState = 'expired' | 'renewal_requested' | 'reminder' | 'active';

export function remoteDeviceLifetimeState(device: RemoteDevice): RemoteDeviceLifetimeState {
  if (device.expired) return 'expired';
  if (device.renewal_requested_at !== null) return 'renewal_requested';
  if (device.reminder_day !== null) return 'reminder';
  return 'active';
}

/** The lifetime part of a paired device row's description. */
export function remoteDeviceLifetime(device: RemoteDevice, formatTime: (seconds: number) => string): string {
  const ends = Math.min(device.expires_at, device.idle_expires_at);
  if (device.expired) return `approval expired ${formatTime(ends)}; renew to restore it`;
  if (device.renewal_requested_at !== null) return `asks to be renewed · expires ${formatTime(ends)}`;
  return `expires ${formatTime(ends)}`;
}

/** HS2-MSXYJN: a certificate row's description. Expiry comes first, so a narrow row keeps it. An Export
 * Needed row names Download Renewal for a manager with host access (`local`), and the host for any other
 * manager, who cannot download it (HS2-6GZ1XX). */
export function certificateSummary(
  certificate: ClientCertificate,
  formatTime: (seconds: number) => string,
  local = true,
): string {
  const role =
    certificate.role === 'read_only'
      ? 'read-only'
      : certificate.role === 'read_write'
        ? 'read-write'
        : certificate.role === 'deny'
          ? 'denied'
          : 'read-write (no role set)';
  if (certificate.state === 'awaiting_device' && certificate.renewal_exported_at !== null)
    return `Renewal downloaded ${formatTime(certificate.renewal_exported_at)} · import it on the device · ${role}`;
  if (certificate.state === 'awaiting_device')
    return `Renewed · the device collects it on its next connection · ${role}`;
  if (certificate.state === 'export_needed')
    return local
      ? `Renewed after the old certificate expired · Download Renewal once and copy it to the device · ${role}`
      : `Renewed after the old certificate expired · download it on the host, or run hotsheet-cli cert export ${certificate.name} there · ${role}`;
  const verb = certificate.state === 'expired' ? 'Expired' : 'Expires';
  return `${verb} ${formatTime(certificate.expires_at)} · ${role}`;
}

/** HS2-MSXYJN: the host certificate row's description. */
export function hostCertificateSummary(certificate: HostCertificate, formatTime: (seconds: number) => string): string {
  return `${certificate.state === 'expired' ? 'Expired' : 'Expires'} ${formatTime(certificate.expires_at)}`;
}

/** The description line of a pending request row: the request id the owner compares with the
 * requesting browser first, then its expiry and origin. */
export function pendingDeviceSummary(pending: RemotePendingDevice, formatTime: (seconds: number) => string): string {
  return pending.approved
    ? `Request ${pending.id} · waiting for ${pending.origin} to finish pairing`
    : `Request ${pending.id} · expires ${formatTime(pending.expires_at)} · ${pending.origin}`;
}

/** Clock time for a Unix timestamp in seconds, in the browser's locale. A time in another year names
 * it, so a host certificate's 397-day expiry never reads as this year's date (HS2-MSXYJN). */
export function deviceTime(seconds: number, nowMs: number = Date.now()): string {
  const date = new Date(seconds * 1000);
  return date.toLocaleString(undefined, {
    ...(date.getFullYear() === new Date(nowMs).getFullYear() ? {} : { year: 'numeric' }),
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
  });
}

/** HS2-KQ8NEP: Download Renewal as `.p12` (docs/contracts/v1/openapi.yaml
 * `export_device_certificate_renewal_p12`): the archive, its file name and the generated passphrase. */
export interface P12Export {
  file_name: string;
  media_type: string;
  p12_base64: string;
  passphrase: string;
  friendly_name: string;
  fingerprint: string;
}

/** Parse the host's `.p12` answer; a missing or mistyped field fails here, naming the field. */
export function parseP12Export(value: unknown): P12Export {
  if (typeof value !== 'object' || value === null || Array.isArray(value))
    throw new Error('The host returned an invalid .p12 package (body).');
  const body = value as Record<string, unknown>,
    field = (key: keyof P12Export) => {
      const entry = body[key];
      if (typeof entry !== 'string' || entry === '')
        throw new Error(`The host returned an invalid .p12 package (${key}).`);
      return entry;
    };
  return {
    file_name: field('file_name'),
    media_type: field('media_type'),
    p12_base64: field('p12_base64'),
    passphrase: field('passphrase'),
    friendly_name: field('friendly_name'),
    fingerprint: field('fingerprint'),
  };
}
