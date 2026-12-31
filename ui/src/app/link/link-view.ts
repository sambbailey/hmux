import { TicketState } from '../api.service';
import { LastSeen, LinkState, LinkTicket } from './link.service';

export type LinkAction = 'changes' | 'bringIn' | 'bringInAnyway' | 'undo' | 'push' | 'fix' | 'openFix' | 'retry' | 'retryPush' | 'reconnect';
export interface LinkButton {
  text: string;
  action: LinkAction;
}
/** What the title-bar pill and its card say. */
export interface LinkView {
  kind: 'ready' | 'working' | 'fixing' | 'done' | 'clash' | 'dirty' | 'checks' | 'pushFailed' | 'failed' | 'offline';
  pill: string;
  title: string;
  /** The card's dot: none, green, amber, red or a grey "offline". */
  tone?: 'ok' | 'warn' | 'bad' | 'off';
  text?: string;
  tickets?: LinkTicket[];
  more?: string;
  files?: string[];
  output?: string;
  buttons: LinkButton[];
}

export interface LinkViewInput {
  state: LinkState | null;
  /** The remote's name. */
  name: string;
  online: boolean;
  lastSeen: LastSeen | null;
  now: number;
}

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

function ago(ms: number): string {
  const min = Math.max(0, Math.floor(ms / 60_000));
  if (min < 1) return 'just now';
  if (min < 60) return `${plural(min, 'minute')} ago`;
  const h = Math.floor(min / 60);
  return h < 24 ? `${plural(h, 'hour')} ago` : `${plural(Math.floor(h / 24), 'day')} ago`;
}

const TRY_AGAIN: LinkButton = { text: 'Try again', action: 'retry' };
const SEE: LinkButton = { text: 'See changes', action: 'changes' };
const FIX: LinkButton = { text: 'Let Claude fix it', action: 'fix' };

/** Where the ticket that brings the work in has got to. */
const FIXING: Record<TicketState, string> = {
  backlog: 'It has not started yet.',
  in_progress: 'Claude is working on it.',
  blocked: 'It is blocked and needs you.',
  review: 'It is in Review.',
  done: '',
};

/** Null when there is nothing to say. */
export function linkView(i: LinkViewInput): LinkView | null {
  const { state: s, name, online, lastSeen } = i;
  if (!s) return null;
  const base = s.base;
  if (s.phase !== 'idle') {
    const title = { bringingIn: 'Bringing in…', checking: 'Running checks…', pushing: 'Pushing…' }[s.phase];
    return { kind: 'working', pill: 'Bringing in…', title, buttons: [] };
  }
  const waiting = s.tickets.length + s.otherCommits;
  const o = s.outcome;
  if (s.fixing && waiting && (!o || o.kind === 'clash' || o.kind === 'checksFailed')) {
    const { label, state } = s.fixing;
    const why = o?.kind === 'clash' ? 'Some files clash. ' : o ? 'Checks failed on the combined code. ' : '';
    const queued = state === 'backlog';
    return { kind: 'fixing', tone: 'warn', pill: queued ? `${label} not started` : `Fixing in ${label}`, title: `${label} ${queued ? 'will bring' : 'is bringing'} ${name}’s work in`, text: `${why}${FIXING[state]} Your ${base} has not changed.`, buttons: [TRY_AGAIN, { text: `Open ${label}`, action: 'openFix' }] };
  }
  if (o?.kind === 'clash') {
    const n = o.paths.length;
    return { kind: 'clash', tone: 'warn', pill: `${plural(n, 'file')} ${n === 1 ? 'clashes' : 'clash'}`, title: `${plural(n, 'file')} ${n === 1 ? 'needs' : 'need'} sorting out`, text: `Your ${base} has not changed.`, files: o.paths, buttons: [SEE, FIX] };
  }
  if (o?.kind === 'dirty') return { kind: 'dirty', tone: 'warn', pill: 'Not brought in', title: o.on ? `Commit or stash these on ${o.on} first` : 'Commit or stash these first', files: o.paths, buttons: [TRY_AGAIN] };
  if (o?.kind === 'checksFailed') return { kind: 'checks', tone: 'bad', pill: 'Checks failed', title: 'Checks failed on the combined code', text: `Your ${base} has not changed.`, output: o.outputTail, buttons: [FIX] };
  if (o?.kind === 'pushFailed') return { kind: 'pushFailed', tone: 'bad', pill: 'Not pushed', title: `The work is in your ${base}, but not pushed`, text: o.message, buttons: [{ text: 'Try again', action: 'retryPush' }] };
  if (o?.kind === 'failed') return { kind: 'failed', tone: 'bad', pill: 'Not brought in', title: 'Not brought in', text: o.message, buttons: [TRY_AGAIN] };
  // Done stays until there is new work.
  if (o?.kind === 'done' && !waiting) {
    if (o.pushed) return null;
    const ahead = s.aheadOfOrigin;
    const title = o.tickets ? `${plural(o.tickets, 'ticket')} ${o.tickets === 1 ? 'is' : 'are'} in your ${base}` : `${name}’s work is in your ${base}`;
    const behind = ahead ? ` Your ${base} is ${plural(ahead, 'commit')} ahead of GitHub.` : '';
    const buttons: LinkButton[] = [...(s.undo ? [{ text: 'Undo', action: 'undo' } as const] : []), { text: 'Push…', action: 'push' }];
    return { kind: 'done', tone: 'ok', pill: 'Brought in', title, text: `Nothing was pushed.${behind}`, buttons };
  }
  const running = lastSeen?.running ?? 0;
  if (!online && (waiting || running)) {
    const had = running ? `It had ${plural(running, 'ticket')} running when last seen, ${ago(i.now - lastSeen!.at)}. ` : '';
    return { kind: 'offline', tone: 'off', pill: `${name} offline`, title: `Can’t reach ${name}`, text: `${had}Its work stays there until it is back.`, buttons: [{ text: 'Try again', action: 'reconnect' }] };
  }
  if (!waiting) return null;
  const tickets = s.tickets.length;
  const commits = plural(s.otherCommits, 'new commit');
  const view: LinkView = {
    kind: 'ready',
    pill: `${tickets || s.otherCommits} from ${name}`,
    title: tickets ? `${name} finished ${plural(tickets, 'ticket')}` : `${name} has ${commits}`,
    text: 'Reviewed and merged there. Not on this Mac yet.',
    tickets: s.tickets,
    more: tickets && s.otherCommits ? `and ${plural(s.otherCommits, 'other commit')}` : undefined,
    buttons: [SEE, { text: 'Bring in', action: 'bringIn' }],
  };
  if (s.rewritten) {
    return { ...view, title: `Commits you sent to ${name} are gone from ${base}`, text: 'Bringing work in returns them.', tickets: undefined, more: undefined, buttons: [SEE, { text: 'Bring in anyway', action: 'bringInAnyway' }] };
  }
  return view;
}

/** The body of the "Push master?" confirm. */
export function pushWarning(base: string, ahead: number | null): string {
  const what = ahead ? `all ${plural(ahead, 'commit')}` : 'every commit';
  return `This sends ${what} on your ${base} that GitHub doesn't have, your own included.`;
}
