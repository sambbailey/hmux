import { Injectable, inject, signal } from '@angular/core';
import { topLevel } from '../acp-subagents';
import { AgentDto, GroupDto, HmuxApi, TermUse } from '../api.service';
import { groupOf, leaves } from '../group-layout';
import { isClaudeTab } from '../harness';
import { Toasts } from '../toasts.service';
import { WorkspaceStore } from '../workspace-store';

/** A terminal with nothing but a shell in it: only these can be linked. */
export function isPlainTerminal(a: AgentDto): boolean {
  return a.kind === 'shell' && !a.claudeActive;
}

/** Who holds the terminals that are linked to an agent, and which of them ask for a password. */
@Injectable({ providedIn: 'root' })
export class TermLinks {
  private readonly api = inject(HmuxApi);
  private readonly workspaces = inject(WorkspaceStore);
  private readonly toasts = inject(Toasts);
  private readonly uses = signal<TermUse[]>([]);
  /** Settings › Agents can use linked terminals: this Mac's, not a remote's. */
  readonly wanted = signal(true);
  /** The machines that can link terminals ('' is this one); an older remote can't. */
  private readonly able = signal<ReadonlySet<string>>(new Set());
  /** Events received, so an answer asked for before one does not replace it. */
  private events = 0;

  use(terminalId: string): TermUse | null {
    return this.uses().find((u) => u.termId === terminalId) ?? null;
  }

  /** The name of the agent using it. */
  agentOn(terminalId: string): string | null {
    const u = this.use(terminalId);
    return u?.by === 'agent' ? u.name : null;
  }

  /** It is linked, and its agent can use it now: one it opened also with the switch off, through `hmux term`. */
  linked(a: AgentDto): boolean {
    return !!a.link && isPlainTerminal(a) && (this.allowed(a) || a.link.opened);
  }

  /** It can be linked to an agent. */
  offers(a: AgentDto): boolean {
    return isPlainTerminal(a) && this.allowed(a) && this.able().has(this.machine(a));
  }

  /** The agents a terminal can be linked to: only Claude tabs have the tools for it. Those in its split come first. */
  targets(terminal: AgentDto): { agent: AgentDto; beside: boolean }[] {
    const ws = this.workspaces.workspaceOf(terminal.id);
    if (!ws) return [];
    const group = groupOf(ws.groups, terminal.id);
    const near = new Set(group ? leaves(group.tree) : []);
    const all = topLevel(ws.agents).filter((a) => a.kind !== 'shell' && (a.kind !== 'acp' || isClaudeTab(a)));
    return all.map((agent) => ({ agent, beside: near.has(agent.id) })).sort((a, b) => Number(b.beside) - Number(a.beside));
  }

  /**
   * The links a drop makes: a terminal that came into a split with an agent goes to that agent.
   * `before` and `after` are the workspace's groups. A terminal that is linked keeps its agent, and
   * moving tabs around inside one split links nothing, so an unlinked terminal stays unlinked.
   * With several agents it is the one dropped on; else none, as hmux can't tell which is meant.
   */
  dropped(dragId: string, targetId: string, before: GroupDto[], after: GroupDto[]): { terminal: AgentDto; agentId: string } | null {
    const members = (groups: GroupDto[]) => {
      const g = groupOf(groups, dragId);
      return g ? leaves(g.tree) : [];
    };
    const now = members(after);
    const was = members(before);
    const agents = this.workspaces.workspaceOf(dragId)?.agents ?? [];
    const terminal = [dragId, targetId].map((id) => agents.find((a) => a.id === id)).find((a) => !!a && isPlainTerminal(a));
    if (!terminal || terminal.link || !now.includes(terminal.id)) return null;
    const can = new Set(this.targets(terminal).map((t) => t.agent.id));
    const other = terminal.id === dragId ? targetId : dragId;
    const near = now.filter((id) => can.has(id));
    const agentId = near.includes(other) ? other : terminal.id === dragId && near.length === 1 ? near[0] : null;
    if (!agentId || (was.includes(terminal.id) && was.includes(agentId))) return null;
    return { terminal, agentId };
  }

  /** Link a terminal that was dropped beside an agent, where its machine and the switch allow it. */
  async linkDropped(terminal: AgentDto, agentId: string): Promise<void> {
    if (!this.allowed(terminal)) return;
    if (!this.offers(terminal)) await this.ask(terminal);
    if (this.offers(terminal)) await this.run((api) => api.linkTerminal(terminal.id, agentId));
  }

  /** Follow the runtime's list; returns how to stop. */
  start(): Promise<() => void> {
    return this.api.onTerminalsChanged((l) => {
      this.events++;
      this.uses.set(l);
    });
  }

  /** Ask for the list. A runtime from before linked terminals leaves it as it was. */
  async refresh(): Promise<void> {
    const seen = this.events;
    try {
      const l = await this.api.terminalUses();
      this.know('', true);
      if (seen === this.events) this.uses.set(l);
    } catch {
      /* it has none */
    }
  }

  /** Ask the machine a terminal is on whether it can link it. */
  async ask(a: AgentDto): Promise<void> {
    const machine = this.machine(a);
    try {
      await this.api.terminalUses(machine || undefined);
      this.know(machine, true);
    } catch {
      this.know(machine, false);
    }
  }

  /** Do what a button asks; say so when it did not work. */
  async run(what: (api: HmuxApi) => Promise<void>): Promise<void> {
    try {
      await what(this.api);
    } catch (e) {
      this.toasts.show(e instanceof Error ? e.message : String(e));
    }
  }

  private allowed(a: AgentDto): boolean {
    return this.wanted() || !!this.machine(a);
  }

  private machine(a: AgentDto): string {
    return this.workspaces.workspaceOf(a.id)?.connectionId ?? '';
  }

  private know(machine: string, can: boolean): void {
    if (this.able().has(machine) === can) return;
    this.able.update((s) => new Set(can ? [...s, machine] : [...s].filter((m) => m !== machine)));
  }
}
