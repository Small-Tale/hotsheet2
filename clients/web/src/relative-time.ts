/** Compact elapsed time shared by ticket and Job cards. */
export function formatRelativeTime(timestamp: number, now: number): string {
  const seconds = Math.max(0, (now - timestamp) / 1_000);
  if (seconds < 60) return 'Now';
  if (seconds < 3_600) return `${Math.floor(seconds / 60)}m ago`;
  if (seconds < 86_400) return `${Math.floor(seconds / 3_600)}h ago`;
  return `${Math.floor(seconds / 86_400)}d ago`;
}
