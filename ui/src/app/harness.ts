import { AgentDto, SettingsDto } from './api.service';
import { BRAND_ICONS } from './brand-icons';

/**
 * The agents, besides Claude, that a chat tab can run on their own install and login.
 * Cursor became Grok Build: no new Cursor tabs are offered, but the ones people have still run.
 */
export type HarnessId = 'cursor' | 'codex' | 'grok';

export interface Harness {
  id: HarnessId;
  label: string;
  /** Its mark: one path in a 24x24 box, to fill with `fill-rule="evenodd"`. */
  icon: string;
  /** The command that logs in. */
  login: string;
  /** Why its tab can't start, and what to do about it. */
  missing: { title: string; text: string };
  /** What an empty tab says under the name. */
  welcome: string;
  /** The modes its tabs offer (its adapter's values). */
  modes: { value: string; label: string }[];
  defaultMode: string;
  modelKey: 'cursorModel' | 'codexModel' | 'grokModel';
  modeKey: 'cursorMode' | 'codexMode' | 'grokMode';
  /** The settings page's note under Default model. */
  autoNote: string;
  /** The one under Default mode. */
  modeNote: string;
}

export const HARNESSES: Record<HarnessId, Harness> = {
  cursor: {
    id: 'cursor',
    label: 'Cursor',
    icon: BRAND_ICONS.cursor.path,
    login: 'cursor-agent login',
    missing: {
      title: "cursor-agent isn't installed.",
      text: 'The Cursor tab runs on your own cursor-agent install and login. Install cursor-agent (cursor.com/cli), then send your message again.',
    },
    welcome: 'Ask Cursor to work in this workspace. It asks before it runs a tool or changes a file.',
    modes: [
      { value: 'agent', label: 'Agent' },
      { value: 'plan', label: 'Plan' },
      { value: 'ask', label: 'Ask' },
    ],
    defaultMode: 'agent',
    modelKey: 'cursorModel',
    modeKey: 'cursorMode',
    autoNote: 'For new Cursor tabs. Auto lets Cursor choose.',
    modeNote: 'New Cursor tabs start in this mode.',
  },
  codex: {
    id: 'codex',
    label: 'Codex',
    icon: BRAND_ICONS['codex-openai'].path,
    login: 'codex login',
    missing: {
      title: "Codex isn't installed, or is too old.",
      text: 'The Codex tab runs on your own Codex install and login, version 0.166 or newer. Install or update the Codex CLI or the ChatGPT app, then send your message again.',
    },
    welcome: 'Ask Codex to work in this workspace. The mode below sets what it asks you about first.',
    modes: [
      { value: 'read-only', label: 'Read-only' },
      { value: 'workspace-write', label: 'Workspace access' },
      { value: 'agent', label: 'Auto review' },
      { value: 'agent-full-access', label: 'Full access' },
    ],
    defaultMode: 'agent',
    modelKey: 'codexModel',
    modeKey: 'codexMode',
    autoNote: 'For new Codex tabs. Auto uses the model in your Codex config.',
    modeNote: 'New Codex tabs start in this mode.',
  },
  grok: {
    id: 'grok',
    label: 'Grok Build',
    // Grok Build's own logo: it kept the Cursor cube when Cursor became Grok Build.
    icon: BRAND_ICONS.cursor.path,
    login: 'grok login',
    missing: {
      title: "Grok Build isn't installed.",
      text: 'The Grok Build tab runs on your own Grok Build install and login. Install it (grok.com/product/build), then send your message again.',
    },
    welcome: 'Ask Grok Build to work in this workspace. Settings sets what it asks you about first.',
    modes: [
      { value: 'manual', label: 'Ask first' },
      { value: 'auto', label: 'Auto review' },
      { value: 'always-approve', label: 'Always approve' },
    ],
    defaultMode: 'manual',
    modelKey: 'grokModel',
    modeKey: 'grokMode',
    autoNote: 'For new Grok Build tabs. Auto uses the model in your Grok config.',
    modeNote: 'For every Grok Build tab, from the next time it starts.',
  },
};

export const HARNESS_LIST: Harness[] = Object.values(HARNESSES);

/** The harness a chat tab runs; null for Claude and terminal tabs. */
export function harnessOf(a: Pick<AgentDto, 'kind' | 'acpAgent'>): Harness | null {
  return a.kind === 'acp' && a.acpAgent && a.acpAgent !== 'claude' ? (HARNESSES[a.acpAgent] ?? null) : null;
}

/** hmux's own Claude chat tab: the only one with subagents and background tasks. */
export function isClaudeTab(a: Pick<AgentDto, 'kind' | 'acpAgent'>): boolean {
  return a.kind === 'acp' && !harnessOf(a);
}

/** Why a harness's saved model or mode would be rejected, or null. */
export function harnessSettingsError(s: SettingsDto, maxModel: number): string | null {
  for (const h of HARNESS_LIST) {
    const mode = s[h.modeKey];
    if (mode !== undefined && !h.modes.some((m) => m.value === mode)) {
      const names = h.modes.map((m) => m.label);
      return `${h.label} mode must be ${names.slice(0, -1).join(', ')} or ${names.at(-1)}.`;
    }
    const model = s[h.modelKey];
    if (model != null && (model === '' || /\s/.test(model) || model.length > maxModel)) {
      return `${h.label} model must be a single id of ${maxModel} characters or fewer.`;
    }
  }
  return null;
}
