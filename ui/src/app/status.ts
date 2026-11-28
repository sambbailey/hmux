const LABELS: Record<string, string> = {
  running: 'Running',
  needs_you: 'Needs you',
  done: 'Done',
  idle: 'Idle',
  stopped: 'Stopped',
};

/** Friendly label for an agent status; unknown values pass through. */
export function statusLabel(status: string): string {
  return LABELS[status] ?? status;
}
