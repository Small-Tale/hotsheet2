import type { RegistrySyncStatus } from './server-response-parsers';

export function registrySyncNeedsAttention(status: RegistrySyncStatus | undefined): status is RegistrySyncStatus {
  return status?.state === 'blocked' || status?.state === 'failed';
}

/** Capitalize the server's one-line detail and add its closing punctuation. */
export function registrySyncSentence(detail: string): string {
  const text = detail.trim();
  if (!text) return '';
  const capitalized = text.charAt(0).toUpperCase() + text.slice(1);
  return /[.!?…]$/u.test(capitalized) ? capitalized : `${capitalized}.`;
}
