import type { GitCommitDto, GitFileDto, GitStatusDto } from './api.service';

const plural = (n: number, one: string, many = one + 's') => `${n} ${n === 1 ? one : many}`;

/** Title-bar text: `master ↑18`, `master ↑2 ↓1`, or the detached label. */
export function pillLabel(s: GitStatusDto): string {
  return [s.branch, s.ahead ? `↑${s.ahead}` : '', s.behind ? `↓${s.behind}` : ''].filter(Boolean).join(' ');
}

/** Screen-reader summary of the pill. */
export function pillAria(s: GitStatusDto): string {
  const parts = [s.branch];
  if (!s.base) parts.push('no upstream');
  else if (!s.ahead && !s.behind) parts.push(`up to date with ${s.base}`);
  else {
    if (s.ahead) parts.push(`${plural(s.ahead, 'commit')} ahead of ${s.base}`);
    if (s.behind) parts.push(`${plural(s.behind, 'commit')} behind${s.ahead ? '' : ' ' + s.base}`);
  }
  if (s.files.length) parts.push('uncommitted changes');
  return parts.join(', ');
}

export function groupFiles(files: GitFileDto[]): { tracked: GitFileDto[]; untracked: GitFileDto[] } {
  return { tracked: files.filter((f) => f.tracked), untracked: files.filter((f) => !f.tracked) };
}

/** Tracked files start checked, untracked do not. */
export function defaultSelection(files: GitFileDto[]): Set<string> {
  return new Set(files.filter((f) => f.tracked).map((f) => f.path));
}

export function commitLabel(n: number): string {
  return `Commit ${plural(n, 'file')}`;
}

export function pushLabel(s: GitStatusDto): { text: string; enabled: boolean } {
  if (s.detached) return { text: 'Push', enabled: false };
  if (!s.upstream) return { text: 'Publish branch', enabled: true };
  return s.ahead ? { text: `Push ↑${s.ahead}`, enabled: true } : { text: 'Push', enabled: false };
}

/** Confirm-card question; the count comes from the status, `commits` is only the list shown under it. */
export function pushConfirmText(s: GitStatusDto, _commits: GitCommitDto[]): string {
  if (!s.upstream) return `Publish ${s.branch} to origin/${s.branch} with ${plural(s.ahead, 'commit')}?`;
  return `Push ${plural(s.ahead, 'commit')} from ${s.branch} to ${s.upstream}?`;
}

export function totals(files: GitFileDto[]): { added: number; removed: number } {
  return files.reduce((t, f) => ({ added: t.added + (f.added ?? 0), removed: t.removed + (f.removed ?? 0) }), { added: 0, removed: 0 });
}
