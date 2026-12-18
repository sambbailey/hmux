import type { SettingsDto } from './api.service';
import { effortByValue } from './effort';
import { THEMES, isTheme, isThemeOfKind } from './theme';
import { DEFAULT_MODEL, modelByValue, validModelValue } from './model';

/** Limits match the backend (hmux-core `settings.rs` `validate`). */
export const FONT_MIN = 10;
export const FONT_MAX = 20;
export const MAX_ARGS = 500;
export const MAX_PICK = 100;
export const USAGE_POLL_MINS = [1, 2, 5];
export const COMPACT_MIN = 50;
export const COMPACT_MAX = 95;
export const COMPACT_STEP = 5;
export const ASK_MIN = 1;
export const ASK_MAX = 10;
export const DEFAULT_ASK_THRESHOLD = 4;

/** Advisors Settings offers (hmux-core `agent_rules::ADVISOR_ALIASES`). */
export const ADVISOR_CHOICES: { value: string | null; label: string }[] = [
  { value: null, label: 'Off' },
  { value: 'opus', label: 'Opus 5.5' },
  { value: 'fable', label: 'Fable 5.2' },
];

/** Whether `--advisor <v>` is accepted: `opus`, `fable`, `sonnet` or a `claude-…` id. */
export function validAdvisor(v: string): boolean {
  return /^(opus|fable|sonnet|claude-[a-z0-9][a-z0-9.-]{0,62})$/.test(v);
}

/**
 * The Appearance font size whose UI text renders at scale 1. 12 (not the 13pt
 * default) gives the whole UI a slightly larger base (~8%): the stylesheet px
 * values were authored a touch small. The terminal uses the font size as is.
 */
export const UI_TEXT_BASE = 12;

/** The `--text-scale` the UI text uses for an Appearance font size. */
export function uiTextScale(fontSize: number): number {
  return fontSize / UI_TEXT_BASE;
}

export const DEFAULT_SETTINGS: SettingsDto = {
  claudeArgs: '', banners: true, sound: true, alertSound: 'pop', fontSize: 13,
  hmuxStatusline: false,
  hmuxSkill: false,
  usageMeter: true,
  usageBackground: true,
  usagePollMins: 1,
  agentTeams: false,
  agentFolders: 'same',
  claudeMode: 'default',
  cursorMode: 'agent',
  autoCompact: true,
  autoCompactThreshold: 90,
  useDefaultSettings: true,
  haikuExplorers: false,
  askThreshold: DEFAULT_ASK_THRESHOLD,
  theme: 'dark',
  themeDark: 'dark',
  themeLight: 'light',
};

/** Why the settings would be rejected, or null when they are valid. Never clamps. */
export function validateSettings(s: SettingsDto): string | null {
  if (!Number.isInteger(s.fontSize) || s.fontSize < FONT_MIN || s.fontSize > FONT_MAX) {
    return `Font size must be a whole number from ${FONT_MIN} to ${FONT_MAX}.`;
  }
  if (!isTheme(s.theme)) return `Theme must be one of ${THEMES.map((t) => t.label).join(', ')}.`;
  if (s.themeDark !== undefined && !isThemeOfKind(s.themeDark, 'dark')) return 'System dark theme must be a dark theme.';
  if (s.themeLight !== undefined && !isThemeOfKind(s.themeLight, 'light')) return 'System light theme must be a light theme.';
  if (s.defaultModel != null && (s.defaultModel === DEFAULT_MODEL || !validModelValue(s.defaultModel))) {
    return 'Default model must be one of the listed models.';
  }
  if (!USAGE_POLL_MINS.includes(s.usagePollMins)) return 'Usage check interval must be 1, 2 or 5 minutes.';
  const t = s.autoCompactThreshold;
  if (t !== undefined && (!Number.isInteger(t) || t < COMPACT_MIN || t > COMPACT_MAX)) {
    return `Auto-compact threshold must be a whole number from ${COMPACT_MIN} to ${COMPACT_MAX}.`;
  }
  if (s.cursorMode !== undefined && !CURSOR_TAB_MODES.some((m) => m.value === s.cursorMode)) {
    return 'Cursor mode must be Agent, Plan or Ask.';
  }
  if (s.cursorModel != null && (s.cursorModel === '' || /\s/.test(s.cursorModel) || s.cursorModel.length > MAX_PICK)) {
    return 'Cursor model must be a single id of 100 characters or fewer.';
  }
  if (s.advisorModel != null && !validAdvisor(s.advisorModel)) return 'Advisor must be one of the listed models.';
  const a = s.askThreshold;
  if (a !== undefined && (!Number.isInteger(a) || a < ASK_MIN || a > ASK_MAX)) {
    return `Ask threshold must be a whole number from ${ASK_MIN} to ${ASK_MAX}.`;
  }
  if (/[\r\n]/.test(s.claudeArgs)) return 'Flags cannot contain a newline.';
  if (s.claudeArgs.length > MAX_ARGS) return `Flags must be ${MAX_ARGS} characters or fewer.`;
  return null;
}

/** The permission modes a Claude tab offers (the ACP adapter's values). */
export const CLAUDE_TAB_MODES = [
  { value: 'default', label: 'Manual' },
  { value: 'acceptEdits', label: 'Accept edits' },
  { value: 'plan', label: 'Plan' },
  { value: 'auto', label: 'Auto' },
  { value: 'bypassPermissions', label: 'Bypass permissions' },
];

/** The modes a Cursor tab offers (cursor-agent's ACP values). */
export const CURSOR_TAB_MODES = [
  { value: 'agent', label: 'Agent' },
  { value: 'plan', label: 'Plan' },
  { value: 'ask', label: 'Ask' },
];

/** What a new Claude tab will start with, as footer labels (before the adapter reports the real values). */
export function plannedStart(s: SettingsDto | null): { model: string; effort: string; mode: string } {
  const m = s?.defaultModel;
  const model = !m || m === DEFAULT_MODEL ? 'Default' : (modelByValue(m)?.label ?? (/^[a-z]+$/.test(m) ? m[0].toUpperCase() + m.slice(1) : m));
  return {
    model,
    effort: effortByValue(s?.claudeEffort)?.label ?? 'Default',
    mode: CLAUDE_TAB_MODES.find((x) => x.value === (s?.claudeMode ?? 'default'))?.label ?? 'Manual',
  };
}
