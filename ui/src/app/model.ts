import { Injectable, inject, signal } from '@angular/core';
import { AgentDto, HmuxApi } from './api.service';

/** What `/model <alias>` accepts; `default` resets to Claude Code's default. */
export type ModelAlias = 'opus' | 'sonnet' | 'haiku' | 'default';

export interface ModelChoice {
  alias: ModelAlias;
  label: string;
}

/** The model picker's (and the tab menu's Model ▸) choices, in order. */
export const MODEL_CHOICES: ModelChoice[] = [
  { alias: 'opus', label: 'Opus' },
  { alias: 'sonnet', label: 'Sonnet' },
  { alias: 'haiku', label: 'Haiku' },
  { alias: 'default', label: 'Default' },
];

/** Settings → Agents → Default model (`null` = Claude Code's own default). */
export const DEFAULT_MODEL_CHOICES: { value: string | null; label: string }[] = [
  { value: null, label: 'Claude Code default' },
  { value: 'opus', label: 'Opus' },
  { value: 'sonnet', label: 'Sonnet' },
  { value: 'haiku', label: 'Haiku' },
];

/** Shown while busy: `/model` would land in the middle of a task. */
export const BUSY_HINT = 'Finish or stop the current task first';

/** `/model` is only sent to an agent that is waiting at its prompt. */
export function canSwitchModel(agent: AgentDto): boolean {
  return agent.status === 'idle' || agent.status === 'done';
}

/** A Claude tab: a Claude agent, or a Terminal currently running Claude Code. */
export function showsModel(agent: AgentDto): boolean {
  const claudeActive = (agent as AgentDto & { claudeActive?: boolean }).claudeActive;
  return (agent.kind ?? 'claude') === 'claude' || claudeActive === true;
}

/** The family alias in a model id (`claude-opus-5-5` → `opus`), if any. */
export function aliasOf(modelId: string | null | undefined): ModelAlias | null {
  const id = (modelId ?? '').toLowerCase();
  return (['opus', 'sonnet', 'haiku'] as const).find((a) => id.includes(a)) ?? null;
}

/** An optimistic pick, shown dimmed until the statusline reports a new model. */
export interface PendingModel {
  alias: ModelAlias;
  label: string;
  /** The model the agent reported when it was picked; any change confirms. */
  from: string | null;
  at: number;
}

/** How long an unconfirmed pick is shown before falling back to the reported model. */
export const PENDING_MS = 30_000;
/** Text and Enter go in separate writes, so Claude Code sees a keypress, not a paste. */
const ENTER_DELAY_MS = 60;
/** A pane just selected may still be attaching: retry the write for up to ~2 s. */
const ATTACH_RETRIES = 12;
const ATTACH_RETRY_MS = 150;

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Switches an agent's model by typing `/model <alias>` into its pane. */
@Injectable({ providedIn: 'root' })
export class ModelSwitcher {
  private readonly api = inject(HmuxApi);
  /** Optimistic picks by agent id. */
  readonly pending = signal<Record<string, PendingModel>>({});

  /**
   * The label to show and whether it is still unconfirmed. Unknown model →
   * "Model".
   */
  display(agent: AgentDto, now = Date.now()): { label: string; pending: boolean } {
    const p = this.pending()[agent.id];
    const reported = agent.model ?? null;
    if (p && p.from === reported && now - p.at < PENDING_MS) return { label: p.label, pending: true };
    return { label: reported ?? 'Model', pending: false };
  }

  /**
   * Type `/model <alias>` + Enter into the agent's pane. Refuses (false)
   * unless the agent is idle or done. Retries while the pane attaches.
   */
  async choose(agent: AgentDto, choice: ModelChoice): Promise<boolean> {
    if (!canSwitchModel(agent)) return false;
    await this.write(agent.id, `/model ${choice.alias}`);
    await sleep(ENTER_DELAY_MS);
    await this.api.writePane(agent.id, '\r');
    const current = aliasOf(agent.modelId) ?? aliasOf(agent.model);
    if (choice.alias !== current) {
      const p: PendingModel = { alias: choice.alias, label: choice.label, from: agent.model ?? null, at: Date.now() };
      this.pending.update((m) => ({ ...m, [agent.id]: p }));
      setTimeout(() => {
        if (this.pending()[agent.id] !== p) return;
        this.pending.update(({ [agent.id]: _, ...rest }) => rest);
      }, PENDING_MS);
    }
    return true;
  }

  private async write(agentId: string, data: string): Promise<void> {
    for (let i = 0; ; i++) {
      try {
        await this.api.writePane(agentId, data);
        return;
      } catch (e) {
        if (i >= ATTACH_RETRIES || !String(e).includes('not attached')) throw e;
        await sleep(ATTACH_RETRY_MS);
      }
    }
  }
}
