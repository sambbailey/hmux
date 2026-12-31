import { FileChangeDto, WorkspaceLinkDto } from '../api.service';
import { RemoteDto } from '../remotes.service';
import { LinkState, LinkTicket } from './link.service';

/**
 * The browser mock's linked workspace (`?mock=1&link=…`): `w1` is linked to
 * devbox, and the value picks the state the pill shows.
 */
export const MOCK_LINK_SCENES = ['ready', 'commits', 'rewritten', 'checking', 'done', 'pushed', 'clash', 'fixing', 'dirty', 'checks', 'pushfailed', 'failed', 'offline'] as const;
export type MockLinkScene = (typeof MOCK_LINK_SCENES)[number];

export const MOCK_LINK_REMOTE: RemoteDto = { id: 'mock-devbox', name: 'devbox', sshHost: 'devbox', daemonPort: 7777 };
export const MOCK_LINK: WorkspaceLinkDto = { remoteId: 'mock-devbox', remoteName: 'devbox', remoteWorkspaceId: 'r1', remotePath: '/home/you/code/tallycsv', autoBringIn: false, pushAfter: false, newOnRemote: false, shareSettings: true, numbered: true };

export const MOCK_LINK_TICKETS: LinkTicket[] = (
  [
    [41, 'Export totals by month', 212, 18],
    [42, 'Skip blank rows on import', 38, 6],
    [43, 'Date formats per column', 164, 40],
    [44, 'Faster parse for big files', 97, 71],
    [46, 'Error list you can copy', 55, 9],
  ] as const
).map(([id, title, additions, deletions]) => ({ id, label: `T-${id}`, title, additions, deletions, mergeSha: String(id).repeat(20) }));

export const MOCK_LINK_CHANGES: FileChangeDto[] = [
  { path: 'src/parse/dates.ts', status: 'M', old: 'export const parse = (s: string) => new Date(s);\n', new: 'export const parse = (s: string, format = "iso") => parseWith(s, format);\n' },
  { path: 'src/parse/columns.ts', status: 'A', old: null, new: 'export const columns = [];\n' },
];

export function mockLinkState(scene: MockLinkScene): LinkState {
  const waiting: LinkState = { phase: 'idle', base: 'master', tip: 'f'.repeat(40), tickets: MOCK_LINK_TICKETS, otherCommits: 2, additions: 566, deletions: 144, rewritten: false, skipped: false, outcome: null, undo: null, aheadOfOrigin: 0 };
  const clean: LinkState = { ...waiting, tickets: [], otherCommits: 0, additions: 0, deletions: 0 };
  const files = ['src/parse/dates.ts', 'src/parse/columns.ts'];
  switch (scene) {
    case 'commits':
      return { ...waiting, tickets: [] };
    case 'rewritten':
      return { ...waiting, rewritten: true };
    case 'checking':
      return { ...waiting, phase: 'checking' };
    case 'done':
      return { ...clean, aheadOfOrigin: 5, undo: { before: 'a', after: 'b', tickets: 5 }, outcome: { kind: 'done', tickets: 5, pushed: false } };
    case 'pushed':
      return { ...clean, outcome: { kind: 'done', tickets: 5, pushed: true } };
    case 'clash':
      return { ...waiting, outcome: { kind: 'clash', paths: files } };
    case 'fixing':
      return { ...waiting, outcome: { kind: 'checksFailed', outputTail: '1 failed' }, fixing: { id: 49, label: 'T-49', state: 'in_progress' } };
    case 'dirty':
      return { ...waiting, outcome: { kind: 'dirty', paths: files } };
    case 'checks':
      return { ...waiting, outcome: { kind: 'checksFailed', outputTail: ' FAIL  src/parse/dates.spec.ts\n  expected "2026-01-02" to equal "2026-02-01"\n\n Tests  1 failed | 41 passed' } };
    case 'pushfailed':
      return { ...clean, undo: { before: 'a', after: 'b', tickets: 5 }, outcome: { kind: 'pushFailed', message: '! [rejected] master -> master (fetch first)' } };
    case 'failed':
      return { ...waiting, outcome: { kind: 'failed', message: 'master kept moving; try again' } };
    default:
      return waiting;
  }
}
