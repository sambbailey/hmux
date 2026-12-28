/** What a machine needs to alert this phone (`alerts_info`). */
export interface AlertsInfo {
  phoneId: string;
  name: string;
  token: string;
  sandbox: boolean;
}

/**
 * How many questions the owner has in front of them. Null while that is not
 * known: every machine must have answered `since` the app came to the front.
 */
export function shown(machines: { up: boolean; lastSeen: number | null }[], count: number, since: number): number | null {
  const all = machines.length > 0 && machines.every((m) => m.up && m.lastSeen !== null && m.lastSeen >= since);
  return all ? count : null;
}

export interface AlertsDeps {
  /** hmux is on screen. */
  visible(): boolean;
  /** Null when the owner does not allow alerts. Asks them the first time. */
  info(): Promise<AlertsInfo | null>;
  register(machine: string, info: AlertsInfo): Promise<unknown>;
  /** Sets the badge and clears the alerts. */
  seen(count: number): Promise<void>;
}

/**
 * Tells each machine where to alert this phone. A machine takes it that the
 * owner sees what is open then, so only with the app on screen.
 */
export class Alerts {
  constructor(private readonly d: AlertsDeps) {}

  /** These machines are connected: one is new, or the app came back. */
  async connected(machines: string[]): Promise<void> {
    if (!machines.length || !this.d.visible()) return;
    const info = await this.d.info().catch(() => null);
    if (!info || !this.d.visible()) return;
    // One without alerts is an older hmux.
    await Promise.allSettled(machines.map((m) => this.d.register(m, info)));
  }

  /** See `shown`. */
  list(count: number | null): void {
    if (count !== null && this.d.visible()) this.d.seen(count).catch(() => {});
  }
}
