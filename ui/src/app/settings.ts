import type { SettingsDto } from './api.service';
import { DEFAULT_MODEL, validModelValue } from './model';

/** Limits match the backend (hmux-core `settings.rs` `validate`). */
export const FONT_MIN = 10;
export const FONT_MAX = 20;
export const MAX_ARGS = 500;
export const USAGE_POLL_MINS = [1, 2, 5];

export const DEFAULT_SETTINGS: SettingsDto = {
  claudeArgs: '', banners: true, sound: true, fontSize: 13,
  hmuxStatusline: false,
  hmuxSkill: false,
  usageMeter: true,
  usageBackground: true,
  usagePollMins: 1,
  agentTeams: false,
  claudeMode: 'default',
};

/** Why the settings would be rejected, or null when they are valid. Never clamps. */
export function validateSettings(s: SettingsDto): string | null {
  if (!Number.isInteger(s.fontSize) || s.fontSize < FONT_MIN || s.fontSize > FONT_MAX) {
    return `Font size must be a whole number from ${FONT_MIN} to ${FONT_MAX}.`;
  }
  if (s.defaultModel != null && (s.defaultModel === DEFAULT_MODEL || !validModelValue(s.defaultModel))) {
    return 'Default model must be one of the listed models.';
  }
  if (!USAGE_POLL_MINS.includes(s.usagePollMins)) return 'Usage check interval must be 1, 2 or 5 minutes.';
  if (/[\r\n]/.test(s.claudeArgs)) return 'Flags cannot contain a newline.';
  if (s.claudeArgs.length > MAX_ARGS) return `Flags must be ${MAX_ARGS} characters or fewer.`;
  return null;
}
