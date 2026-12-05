/** Running time as "m:ss" (or "h:mm:ss" past an hour); negative clamps to 0:00. */
export function formatElapsed(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, '0');
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${s}` : `${m}:${s}`;
}

/** Worked duration as "1h 12m", "12m" or "45s"; under a minute shows seconds. */
export function formatDuration(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  if (total < 60) return `${total}s`;
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  return h > 0 ? `${h}h ${m}m` : `${m}m`;
}

/**
 * The start of an agent's continuous "working" clock. It starts when the agent
 * runs and survives the turn ending while a background task (a test run) is
 * still going, so the timer doesn't vanish or restart during the wait. It is
 * dropped once the agent is idle with nothing running.
 */
export function nextWorkAnchor(
  prev: number | undefined,
  status: string,
  statusChangedMs: number | null,
  bgRunning: number,
): number | undefined {
  if (status === 'running') return prev ?? statusChangedMs ?? undefined;
  return bgRunning > 0 ? prev : undefined;
}
