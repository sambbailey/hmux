/** Never copied: paths and branches are each machine's own, and so is how many run at once. */
export const OWN_KEYS: readonly string[] = ['worktree_root', 'base_branch', 'max_concurrent'];

export interface SettingDiff {
  key: string;
  mac: unknown;
  remote: unknown;
}

/** The settings both sides know whose values differ, in the Mac's order. */
export function settingsDiff(mac: Record<string, unknown>, remote: Record<string, unknown>): SettingDiff[] {
  return Object.keys(mac)
    .filter((key) => !OWN_KEYS.includes(key) && key in remote && JSON.stringify(mac[key]) !== JSON.stringify(remote[key]))
    .map((key) => ({ key, mac: mac[key], remote: remote[key] }));
}
