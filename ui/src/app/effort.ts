import { Injectable, inject, signal } from '@angular/core';
import { AgentDto, HmuxApi } from './api.service';
import { PENDING_MS, canHoldPick, canSwitchModel, showsModel, typeSlashCommand } from './model';

/** One row of the effort picker: what `/effort <value>` gets, and its label. */
export interface EffortChoice {
  value: string;
  label: string;
}

/** Claude Code's effort levels, lowest first (`/effort`, statusline `effort.level`). */
export const EFFORTS: readonly EffortChoice[] = [
  { value: 'low', label: 'Low' },
  { value: 'medium', label: 'Medium' },
  { value: 'high', label: 'High' },
  { value: 'xhigh', label: 'Extra high' },
  { value: 'max', label: 'Max' },
];

export function effortByValue(value: string | null | undefined): EffortChoice | null {
  return EFFORTS.find((e) => e.value === value) ?? null;
}

/** The pill is for Claude tabs that have reported a known effort level. */
export function showsEffort(agent: AgentDto): boolean {
  return showsModel(agent) && effortByValue(agent.effort) !== null;
}

/** An optimistic pick, shown dimmed until the statusline reports a different level. */
interface PendingEffort {
  value: string;
  /** The level the agent reported when it was picked; any change confirms. */
  from: string | null;
  at: number;
}

/** What the pill shows. */
export interface EffortDisplay {
  label: string;
  value: string;
  /** An unconfirmed pick (shown dimmed). */
  pending: boolean;
}

/** Switches an agent's effort by typing `/effort <level>` into its pane. */
@Injectable({ providedIn: 'root' })
export class EffortSwitcher {
  private readonly api = inject(HmuxApi);
  /** Optimistic picks by agent id. */
  readonly pending = signal<Record<string, PendingEffort>>({});
  /** Picks made mid-task, by agent id: sent once the agent is idle or done. */
  readonly held = signal<Record<string, string>>({});

  /** Hold a pick made mid-task; false when the agent can't hold one (stopped). */
  hold(agent: AgentDto, level: string): boolean {
    if (!canHoldPick(agent) || !effortByValue(level)) return false;
    this.held.update((h) => ({ ...h, [agent.id]: level }));
    return true;
  }

  /** Send the held pick, if any, once the agent can take it. */
  async flush(agent: AgentDto): Promise<void> {
    const level = this.held()[agent.id];
    if (!level || !canSwitchModel(agent)) return;
    this.held.update(({ [agent.id]: _, ...rest }) => rest);
    await this.choose(agent, level);
  }

  /** The pending pick while unconfirmed and fresh, else the reported level. */
  display(agent: AgentDto, now = Date.now()): EffortDisplay {
    const h = this.held()[agent.id];
    if (h) return { label: effortByValue(h)!.label, value: h, pending: true };
    const p = this.pending()[agent.id];
    const reported = agent.effort ?? null;
    if (p && p.from === reported && now - p.at < PENDING_MS) {
      return { label: effortByValue(p.value)!.label, value: p.value, pending: true };
    }
    const e = effortByValue(reported);
    return { label: e?.label ?? 'Effort', value: e?.value ?? '', pending: false };
  }

  /**
   * Drop the agent's pending pick once its reported level differs from the
   * one it had when picked: the statusline answered, so the pick is over and
   * must not come back if the level changes again.
   */
  settle(agent: AgentDto): void {
    const p = this.pending()[agent.id];
    if (!p || p.from === (agent.effort ?? null)) return;
    this.pending.update(({ [agent.id]: _, ...rest }) => rest);
  }

  /**
   * Type `/effort <level>` + Enter into the agent's pane. Refuses (false)
   * unless the agent is idle or done, the level is one of {@link EFFORTS},
   * and it differs from the reported one.
   */
  async choose(agent: AgentDto, level: string): Promise<boolean> {
    if (!canSwitchModel(agent) || !effortByValue(level)) return false;
    // The reported level is a no-op, unless a pick is pending: then it undoes it.
    if (level === agent.effort && !this.pending()[agent.id]) return false;
    await typeSlashCommand(this.api, agent.id, `/effort ${level}`);
    const p: PendingEffort = { value: level, from: agent.effort ?? null, at: Date.now() };
    this.pending.update((m) => ({ ...m, [agent.id]: p }));
    setTimeout(() => {
      if (this.pending()[agent.id] !== p) return;
      this.pending.update(({ [agent.id]: _, ...rest }) => rest);
    }, PENDING_MS);
    return true;
  }
}
