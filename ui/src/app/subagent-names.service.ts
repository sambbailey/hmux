import { Injectable, signal } from '@angular/core';
import type { AcpSubagentDto, AcpTabState } from './api.service';
import { Job, MateDot, jobOf } from './mate/job';
import { Look, lookOf } from './mate/looks';

export type SubState = 'working' | 'needs_you' | 'done' | 'failed';

/** One subagent as the lead's chat shows it. */
export interface SubName {
  id: string;
  name: string;
  state: SubState;
  /** Its own tab state: carries the open permission or question. */
  tab: AcpTabState;
}

/** A teammate still on the team, as the lead's chat shows it under the message box. */
export interface PartyMember {
  id: string;
  name: string;
  job: Job;
  look: Look;
  dot: MateDot;
}

function dotOf(s: AcpSubagentDto): MateDot {
  if (s.needsYou) return 'needs_you';
  if (s.running) return 'running';
  return FAILED.includes(s.state.type) ? 'stopped' : 'idle';
}

interface Lead {
  subs: SubName[];
  /** Ids whose name goes (or is gone) once they are not working. */
  hidden: ReadonlySet<string>;
}

/** How long a finished name stays. */
export const DONE_MS = 120_000;

const FAILED = ['crashed', 'not_logged_in', 'claude_not_installed'];
const over = (s: SubName) => s.state === 'done' || s.state === 'failed';

function stateOf(s: AcpSubagentDto): SubState {
  if (s.needsYou) return 'needs_you';
  if (s.running) return 'working';
  return FAILED.includes(s.state.type) ? 'failed' : 'done';
}

/**
 * The plain subagents (not teammates) of each Claude tab, as names in the
 * lead's chat. A finished name stays for `DONE_MS`, or until the owner's next
 * message if that is sooner; a failed one, or one being looked at, has no time limit.
 */
@Injectable({ providedIn: 'root' })
export class SubagentNames {
  private readonly leads = signal<Record<string, Lead>>({});
  /** Finished longer than `DONE_MS` ago. */
  private readonly expired = signal<ReadonlySet<string>>(new Set());
  /** Per lead, the ones whose work is on screen. */
  private readonly viewed = signal<Record<string, readonly string[]>>({});
  private readonly teams = signal<Record<string, PartyMember[]>>({});
  private readonly timers = new Map<string, ReturnType<typeof setTimeout>>();

  /** The backend listed `leadId`'s subagents. */
  update(leadId: string, dtos: AcpSubagentDto[]): void {
    const team = dtos
      .filter((d) => d.teammate && !d.ended)
      .map((d): PartyMember => ({ id: d.id, name: d.name, job: jobOf({ name: d.name, job: d.agent?.job }), look: lookOf({ name: d.name, look: d.agent?.look }), dot: dotOf(d) }));
    this.teams.update((all) => ({ ...all, [leadId]: team }));
    const subs = dtos.filter((d) => !d.teammate).map((d): SubName => ({ id: d.id, name: d.name, state: stateOf(d), tab: d.state }));
    const gone = (this.leads()[leadId]?.subs ?? []).filter((p) => !subs.some((s) => s.id === p.id));
    for (const s of gone) this.unexpire(s.id);
    for (const s of subs) {
      if (s.state !== 'done') this.unexpire(s.id);
      else if (!this.timers.has(s.id) && !this.expired().has(s.id)) this.timers.set(s.id, setTimeout(() => this.expire(s.id), DONE_MS));
    }
    this.leads.update((all) => {
      const before = all[leadId];
      // First listing: what has already finished is from before a relaunch.
      if (!before) return { ...all, [leadId]: { subs, hidden: new Set(subs.filter(over).map((s) => s.id)) } };
      const hidden = new Set(before.hidden);
      for (const s of subs) {
        const prev = before.subs.find((p) => p.id === s.id);
        if (prev && over(prev) && !over(s)) hidden.delete(s.id);
      }
      return { ...all, [leadId]: { subs, hidden } };
    });
  }

  /** The names to show, in the order they started. */
  names(leadId: string): SubName[] {
    const l = this.leads()[leadId];
    if (!l) return [];
    const viewed = this.viewed()[leadId] ?? [];
    return l.subs.filter((s) => !over(s) || (!l.hidden.has(s.id) && (!this.expired().has(s.id) || viewed.includes(s.id))));
  }

  /** The teammates on `leadId`'s team, in the order they joined. */
  party(leadId: string): PartyMember[] {
    return this.teams()[leadId] ?? [];
  }

  /** A teammate picked in the party: the app opens its tab. */
  private readonly mate = signal<string | null>(null);
  readonly mateToOpen = this.mate.asReadonly();

  openMate(id: string): void {
    this.mate.set(id);
  }

  mateOpened(): void {
    this.mate.set(null);
  }

  /** The chat shows the work of these: their names stay while it does. */
  setViewed(leadId: string, ids: readonly string[]): void {
    this.viewed.update((all) => ({ ...all, [leadId]: ids }));
  }

  /** How many are working right now. */
  working(leadId: string): number {
    return this.names(leadId).filter((s) => s.state === 'working').length;
  }

  /** The owner sent the lead a message: finished names go. */
  clearFinished(leadId: string): void {
    this.hide(leadId, (s) => over(s));
  }

  /** The owner stopped it: its name goes once it has stopped. */
  hideWhenDone(leadId: string, id: string): void {
    this.hide(leadId, (s) => s.id === id);
  }

  /** A subagent the owner picked elsewhere (the sidebar's list): its lead's chat pane shows its work. */
  private readonly asked = signal<{ leadId: string; id: string } | null>(null);

  requestPin(leadId: string, id: string): void {
    this.asked.set({ leadId, id });
  }

  /** What to show in `leadId`'s chat, once its name is there; `pinTaken` when shown. */
  pinRequest(leadId: string): string | null {
    const a = this.asked();
    return a?.leadId === leadId && this.names(leadId).some((s) => s.id === a.id) ? a.id : null;
  }

  pinTaken(): void {
    this.asked.set(null);
  }

  private expire(id: string): void {
    this.timers.delete(id);
    this.expired.update((e) => new Set(e).add(id));
  }

  /** It works again, or is gone: a later finish counts from the start. */
  private unexpire(id: string): void {
    clearTimeout(this.timers.get(id));
    this.timers.delete(id);
    if (this.expired().has(id)) this.expired.update((e) => new Set([...e].filter((x) => x !== id)));
  }

  private hide(leadId: string, which: (s: SubName) => boolean): void {
    this.leads.update((all) => {
      const l = all[leadId];
      if (!l) return all;
      return { ...all, [leadId]: { ...l, hidden: new Set([...l.hidden, ...l.subs.filter(which).map((s) => s.id)]) } };
    });
  }
}
