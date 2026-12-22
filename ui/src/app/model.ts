import { Injectable, inject, signal } from '@angular/core';
import { AgentDto, ClaudeModelDto, HmuxApi } from './api.service';

/** One row of the model picker: what is shown, and what `/model <value>` gets. */
export interface ModelChoice {
  /** Sent as `/model <value>` (and `--model <value>`): an alias or a full model id. */
  value: string;
  /** Display name, e.g. "Opus 5.5". */
  label: string;
  /** Muted aside after the name, e.g. "recommended". */
  note?: string;
}

/** `/model default` resets Claude Code to its own default model. */
export const DEFAULT_MODEL = 'default';

/** The picker's first row: Claude Code's own default. */
const DEFAULT_ROW: ModelChoice = { value: DEFAULT_MODEL, label: 'Default', note: 'recommended' };

/**
 * Shown until the user's Claude Code has been asked (or when it can't be):
 * the family aliases, which Claude Code always resolves to its newest model.
 */
export const FALLBACK_MODELS: readonly ModelChoice[] = [
  DEFAULT_ROW,
  { value: 'opus', label: 'Opus' },
  { value: 'fable', label: 'Fable' },
  { value: 'sonnet', label: 'Sonnet' },
  { value: 'haiku', label: 'Haiku' },
];

const models = signal<readonly ModelChoice[]>(FALLBACK_MODELS);

/**
 * Every model hmux offers, in picker order: Default, then what the user's
 * own Claude Code offers (its `/model` list, via `claude_models`). The
 * picker's "All models", the tab menu's Model ▸ (the first
 * {@link MENU_MODEL_COUNT}) and every Default-model setting read this one list.
 */
export const MODELS = models.asReadonly();

/** Replace the list with Claude Code's (an empty list restores {@link FALLBACK_MODELS}). */
export function setClaudeModels(list: readonly ClaudeModelDto[]): void {
  const rows = list
    .filter((m) => m.value !== DEFAULT_MODEL && validModelValue(m.value))
    .map((m) => ({ value: m.value, label: m.name || m.value }));
  models.set(rows.length ? [DEFAULT_ROW, ...rows] : FALLBACK_MODELS);
}

/** Loads {@link MODELS} from the user's Claude Code (the backend caches it). */
@Injectable({ providedIn: 'root' })
export class ClaudeModels {
  private readonly api = inject(HmuxApi);
  private inflight: Promise<void> | null = null;

  /** Ask again; a failure keeps the current list. */
  refresh(): Promise<void> {
    if (!this.inflight) {
      this.inflight = Promise.resolve()
        .then(() => this.api.claudeModels())
        .then((list) => {
          // Nothing usable (the backend never sends an empty list): keep what is shown.
          if (Array.isArray(list) && list.length > 0) setClaudeModels(list);
        })
        .catch(() => {})
        .finally(() => (this.inflight = null));
    }
    return this.inflight;
  }
}

/** The picker's "Favorites" section, by value. */
export const FAVORITE_MODELS: readonly string[] = [DEFAULT_MODEL];

/** How many of {@link MODELS} the tab menu's Model ▸ submenu lists. */
export const MENU_MODEL_COUNT = 5;

/** The model with this value, if hmux lists it. */
export function modelByValue(value: string | null | undefined): ModelChoice | null {
  return MODELS().find((m) => m.value === value) ?? null;
}

/** `claude-opus-5-5[1m]` / `claude-haiku-4-5-20251001` → `claude-opus-5-5` / `claude-haiku-4-5`. */
function baseId(id: string): string {
  return id.toLowerCase().trim().replace(/\[[^\]]*\]$/, '').replace(/-\d{8}$/, '');
}

/** `claude-opus-5-6` → `opus`; `''` for anything that isn't a `claude-<family>-…` id. */
function familyAlias(id: string): string {
  return /^claude-([a-z]+)-/.exec(id)?.[1] ?? '';
}

/**
 * The listed model an agent reports (by id, else by display name), for the
 * check mark. Never "Default": which model that is isn't knowable.
 */
export function listedModel(modelId: string | null | undefined, model?: string | null): ModelChoice | null {
  const id = modelId ? baseId(modelId) : '';
  const name = (model ?? '').toLowerCase().trim();
  const listed = MODELS().filter((m) => m.value !== DEFAULT_MODEL);
  return (
    listed.find((m) => m.value === id) ??
    listed.find((m) => !!name && m.label.toLowerCase() === name) ??
    // An alias row (`opus`) stands for its family's newest model.
    listed.find((m) => !!id && m.value === familyAlias(id)) ??
    null
  );
}

/**
 * The picker row the agent's choice ticks: Default when it chose none (or
 * `default`), the chosen model when hmux lists it, else (an alias such as
 * `opus`, or an id hmux doesn't list) the listed model it reports.
 */
export function chosenValue(agent: AgentDto): string | null {
  const c = agent.modelChoice;
  if (!c || c === DEFAULT_MODEL) return DEFAULT_MODEL;
  return modelByValue(c)?.value ?? listedModel(agent.modelId, agent.model)?.value ?? null;
}

/** Settings → Agents → Default model (`null` = Claude Code's own default), from {@link MODELS}. */
export function defaultModelChoices(): { value: string | null; label: string }[] {
  return MODELS().map((m) => ({
    value: m.value === DEFAULT_MODEL ? null : m.value,
    label: m.note ? `${m.label} (${m.note})` : m.label,
  }));
}

/** Whether `/model <value>` / `--model <value>` is safe to send: an alias or a `claude-…` id. */
export function validModelValue(v: string): boolean {
  return /^(opus|sonnet|haiku|fable|claude-[a-z0-9][a-z0-9.-]{0,62})$/.test(v);
}

/** Shown while busy: `/model` would land in the middle of a task. */
export const BUSY_HINT = 'Finish or stop the current task first';

/** Shown while mid-task: a pick is held and sent when the task ends. */
export const HELD_HINT = 'Applies when the current task finishes';

/** Mid-task: a pick is held until the agent is back at its prompt. */
export function canHoldPick(agent: AgentDto): boolean {
  return agent.status === 'running' || agent.status === 'needs_you';
}

/** `/model` is only sent to an agent that is waiting at its prompt. */
export function canSwitchModel(agent: AgentDto): boolean {
  return agent.status === 'idle' || agent.status === 'done';
}

/** A Claude tab: a Claude agent, or a Terminal currently running Claude Code. */
export function showsModel(agent: AgentDto): boolean {
  return (agent.kind ?? 'claude') === 'claude' || agent.claudeActive === true;
}

/** An optimistic pick, shown dimmed until the statusline reports a new model. */
export interface PendingModel {
  value: string;
  label: string;
  /** The model the agent reported when it was picked; any change confirms. */
  from: string | null;
  at: number;
}

/** How long an unconfirmed pick is shown before falling back to the reported model. */
export const PENDING_MS = 30_000;
/** A pane just selected may still be attaching: retry the write for up to ~2 s. */
const ATTACH_RETRIES = 12;
const ATTACH_RETRY_MS = 150;

export const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Text and Enter go in separate writes, so Claude Code sees a keypress, not a paste. */
export const ENTER_DELAY_MS = 60;

/**
 * Ctrl+E (end of line) and a marker character, so the prompt is never empty
 * when Ctrl+S runs: Claude Code's Ctrl+S stashes a non-empty prompt, but on an
 * empty (or whitespace-only) one it pops an older stash back into the box.
 */
export const STASH_MARK = '\x05x';
/** Claude Code's `chat:stash` key: stashes the prompt, restored after the next submit. */
export const STASH_KEY = '\x13';
export const BACKSPACE = '\x7f';
/** Claude Code restores the stash within ~60 ms of the submit (2.1.332); wait well past that. */
export const RESTORE_DELAY_MS = 300;

/**
 * The writes {@link typeSlashCommand} makes, in order: mark and stash the
 * prompt (whatever the user was half way through typing), type the command,
 * Enter, then (once the stash is restored) Backspace the marker away.
 */
export function slashCommandWrites(command: string): string[] {
  return [STASH_MARK, STASH_KEY, command, '\r', BACKSPACE];
}

/**
 * Type a slash command into a Claude pane without touching the user's draft:
 * the draft is stashed (Ctrl+S) and Claude Code puts it back after the command
 * runs, so the command is never appended to it and submitted with it. Retries
 * the first write while a just-selected pane is still attaching.
 */
export async function typeSlashCommand(api: HmuxApi, agentId: string, command: string): Promise<void> {
  const [mark, stash, cmd, enter, backspace] = slashCommandWrites(command);
  await writePaneWithRetry(api, agentId, mark);
  await sleep(ENTER_DELAY_MS);
  await api.writePane(agentId, stash);
  await sleep(ENTER_DELAY_MS);
  await api.writePane(agentId, cmd);
  await sleep(ENTER_DELAY_MS);
  await api.writePane(agentId, enter);
  await sleep(RESTORE_DELAY_MS);
  await api.writePane(agentId, backspace);
}

/** Write to an agent's pane, retrying while a just-selected pane is still attaching. */
export async function writePaneWithRetry(api: HmuxApi, agentId: string, data: string): Promise<void> {
  for (let i = 0; ; i++) {
    try {
      await api.writePane(agentId, data);
      return;
    } catch (e) {
      if (i >= ATTACH_RETRIES || !String(e).includes('not attached')) throw e;
      await sleep(ATTACH_RETRY_MS);
    }
  }
}

/** The footer pill: the model name, after a muted "Default ·" when the agent is on its default. */
export interface ModelDisplay {
  label: string;
  /** An unconfirmed pick (shown dimmed). */
  pending: boolean;
  /** The agent's choice is Default and `label` is the model it resolved to. */
  isDefault: boolean;
}

/**
 * Switches an agent's model by typing `/model <value>` into its pane, and
 * records the pick as the agent's choice (`set_model_choice`).
 */
@Injectable({ providedIn: 'root' })
export class ModelSwitcher {
  private readonly api = inject(HmuxApi);
  /** Optimistic picks by agent id. */
  readonly pending = signal<Record<string, PendingModel>>({});
  /**
   * Choices just made, by agent id (`null` = Default), shown before the
   * backend's `agent-model` event patches the agent.
   */
  readonly choices = signal<Record<string, string | null>>({});
  /** Picks made mid-task, by agent id: sent once the agent is idle or done. */
  readonly held = signal<Record<string, ModelChoice>>({});

  /** Hold a pick made mid-task; false when the agent can't hold one (stopped). */
  hold(agent: AgentDto, choice: ModelChoice): boolean {
    if (!canHoldPick(agent)) return false;
    this.held.update((h) => ({ ...h, [agent.id]: choice }));
    return true;
  }

  /** Send the held pick, if any, once the agent can take it. */
  async flush(agent: AgentDto): Promise<void> {
    const c = this.held()[agent.id];
    if (!c || !canSwitchModel(agent)) return;
    this.held.update(({ [agent.id]: _, ...rest }) => rest);
    await this.choose(agent, c);
  }

  /** `agent` with any choice just made applied. */
  withChoice(agent: AgentDto): AgentDto {
    const c = this.choices();
    return agent.id in c ? { ...agent, modelChoice: c[agent.id] } : agent;
  }

  /**
   * What the pill shows: an unconfirmed pick (dimmed); else, on Default,
   * the resolved model (with `isDefault`) or "Default" while unknown; else
   * the reported model, the chosen one's name, or "Model".
   */
  display(agent: AgentDto, now = Date.now()): ModelDisplay {
    const a = this.withChoice(agent);
    const h = this.held()[a.id];
    if (h) return { label: h.label, pending: true, isDefault: false };
    const p = this.pending()[a.id];
    const reported = a.model ?? null;
    if (p && p.from === reported && now - p.at < PENDING_MS) return { label: p.label, pending: true, isDefault: false };
    if (chosenValue(a) === DEFAULT_MODEL) {
      return reported ? { label: reported, pending: false, isDefault: true } : { label: 'Default', pending: false, isDefault: false };
    }
    return { label: reported ?? modelByValue(a.modelChoice)?.label ?? 'Model', pending: false, isDefault: false };
  }

  /**
   * Type `/model <value>` + Enter into the agent's pane, then record the
   * choice. Refuses (false) unless the agent is idle or done. Retries while
   * the pane attaches.
   */
  async choose(agent: AgentDto, choice: ModelChoice): Promise<boolean> {
    if (!canSwitchModel(agent)) return false;
    await typeSlashCommand(this.api, agent.id, `/model ${choice.value}`);
    const isDefault = choice.value === DEFAULT_MODEL;
    if (!isDefault && choice.value !== listedModel(agent.modelId, agent.model)?.value) {
      const p: PendingModel = { value: choice.value, label: choice.label, from: agent.model ?? null, at: Date.now() };
      this.pending.update((m) => ({ ...m, [agent.id]: p }));
      setTimeout(() => {
        if (this.pending()[agent.id] !== p) return;
        this.pending.update(({ [agent.id]: _, ...rest }) => rest);
      }, PENDING_MS);
    } else {
      this.pending.update(({ [agent.id]: _, ...rest }) => rest);
    }
    const value = isDefault ? null : choice.value;
    this.choices.update((m) => ({ ...m, [agent.id]: value }));
    try {
      await this.api.setModelChoice(agent.id, value);
    } catch (e) {
      console.warn('saving model choice failed', e);
    }
    return true;
  }

}
