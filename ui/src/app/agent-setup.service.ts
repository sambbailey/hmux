import { DestroyRef, Injectable, inject, signal } from '@angular/core';
import { AgentId, AgentSetupDto, HmuxApi, NewAgentKind, SettingsDto } from './api.service';

export const AGENT_IDS: readonly AgentId[] = ['claude', 'codex', 'grok', 'local'];
/** What a remote project offers: Local runs on this Mac only. */
export const REMOTE_AGENTS: readonly AgentId[] = AGENT_IDS.filter((id) => id !== 'local');

export const AGENT_NAMES: Record<AgentId, string> = { claude: 'Claude', codex: 'Codex', grok: 'Grok Build', local: 'Local' };

/** The agents to offer. All but Local (only ever added by hand) while the list isn't known. */
export function addedAgents(s: SettingsDto | null): AgentId[] {
  const saved = s?.agents;
  return (saved ? AGENT_IDS : REMOTE_AGENTS).filter((id) => !saved || saved.includes(id));
}

/** The agent a new tab of that kind needs; null for a terminal. */
export function agentOfKind(kind: NewAgentKind): AgentId | null {
  if (kind === 'shell') return null;
  return kind === 'acp' ? 'claude' : kind;
}

/** After launch, once the window has settled. */
const FIRST_LOOK_MS = 3_000;

/**
 * Settings › Agents: what this Mac has of Claude, Codex and Grok Build.
 * Nothing polls: it looks once soon after launch (so Agents opens filled in),
 * while Agents is open, and on window focus while an agent the user asked for
 * still waits for its sign-in (that happens in a Terminal tab, with Settings
 * closed).
 */
@Injectable({ providedIn: 'root' })
export class AgentSetupService {
  private readonly api = inject(HmuxApi);
  /** Empty until the first look. */
  readonly agents = signal<AgentSetupDto[]>([]);
  private watchers = 0;
  /** Only the newest look counts. */
  private seq = 0;

  constructor() {
    const onFocus = () => (this.watchers ? void this.refresh() : this.refreshIfPending());
    window.addEventListener('focus', onFocus);
    // `seq` moves with every look and every piece of news.
    const first = setTimeout(() => !this.seq && void this.refresh(), FIRST_LOOK_MS);
    const heard = Promise.resolve()
      .then(() => this.api.onAgentsSetup((e) => this.show(e)))
      .catch(() => undefined);
    inject(DestroyRef).onDestroy(() => {
      window.removeEventListener('focus', onFocus);
      clearTimeout(first);
      void heard.then((off) => off?.());
    });
  }

  /** Agents is on screen, until the returned function runs. */
  watch(): () => void {
    this.watchers++;
    void this.refresh();
    let on = true;
    return () => {
      if (on) this.watchers--;
      on = false;
    };
  }

  /** Look again. A failed look keeps what is shown. */
  async refresh(): Promise<void> {
    const seq = ++this.seq;
    try {
      const all = await this.api.agentsSetup();
      if (seq === this.seq) this.agents.set(all);
    } catch {
      /* The next look may do better. */
    }
  }

  /** Look again if an agent being added may just have been signed in to. */
  refreshIfPending(): void {
    if (this.agents().some((a) => !a.added && a.state === 'signed_out')) void this.refresh();
  }

  async add(id: AgentId): Promise<void> {
    this.show(await this.api.agentAdd(id));
  }

  /** Start its installer. Rejects when that can't start. */
  async install(id: AgentId): Promise<void> {
    const before = this.agents();
    this.show(before.map((a) => (a.id === id ? { id, added: a.added, state: 'installing' as const } : a)));
    try {
      await this.api.agentInstall(id);
    } catch (e) {
      this.show(before);
      throw e;
    }
  }

  cancel(id: AgentId): Promise<void> {
    return this.api.agentInstallCancel(id);
  }

  async remove(id: AgentId): Promise<void> {
    this.show(await this.api.agentRemove(id));
  }

  /** News from the backend; a look already under way is older. */
  private show(all: AgentSetupDto[]): void {
    this.seq++;
    this.agents.set(all);
  }
}
