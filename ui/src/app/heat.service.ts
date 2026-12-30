import { Injectable, signal } from '@angular/core';
import type { AgentDto, Heat, HeatDto } from './api.service';
import { formatDuration } from './elapsed';
import { effectiveKind, limitWaitMs, checksOf } from './status';

interface Entry {
  /** Null: ended, kept so an older fetch does not bring it back. */
  heat: Heat | null;
  /** This machine's clock when the silence began. */
  since: number;
  /** When this was learned. */
  at: number;
}

const key = (agentId: string, sub?: string | null) => (sub ? `${agentId}/${sub}` : agentId);

/** Whether each working agent is active, slow or quiet (`crates/hmux-runtime/src/heat.rs` decides). */
@Injectable({ providedIn: 'root' })
export class HeatService {
  private readonly entries = signal<ReadonlyMap<string, Entry>>(new Map());

  /** An `agent-heat` event. */
  apply(e: HeatDto, now = Date.now()): void {
    this.entries.update((m) => new Map(m).set(key(e.agentId, e.sub), { heat: e.heat, since: now - e.silentMs, at: now }));
  }

  /** A fetched state, asked for at `fetchedAt`: events since then are newer and stay. */
  seed(heats: HeatDto[] | undefined, fetchedAt: number, now = Date.now()): void {
    const next = new Map<string, Entry>();
    for (const e of heats ?? []) next.set(key(e.agentId, e.sub), { heat: e.heat, since: now - e.silentMs, at: now });
    for (const [k, e] of this.entries()) if (e.at >= fetchedAt) next.set(k, e);
    this.entries.set(next);
  }

  /** Null: not working, or a runtime too old to say. */
  heat(agentId: string, sub?: string): Heat | null {
    return this.entries().get(key(agentId, sub))?.heat ?? null;
  }

  /** How long a quiet one has been silent ("9m"); null unless quiet. */
  quietFor(agentId: string, sub: string | undefined, now: number): string | null {
    const e = this.entries().get(key(agentId, sub));
    return e?.heat === 'quiet' ? formatDuration(now - e.since) : null;
  }

  /** The heat a tab shows: only while it runs, and never a teammate's or reviewer's. */
  tabHeat(a: AgentDto): Heat | null {
    if (a.status !== 'running' || checksOf(a) || limitWaitMs(a) !== null || effectiveKind(a) === 'shell' || a.parentId || a.reviewOf) return null;
    return this.heat(a.id);
  }

  tabQuiet(a: AgentDto, now: number): string | null {
    return this.tabHeat(a) === 'quiet' ? this.quietFor(a.id, undefined, now) : null;
  }
}
