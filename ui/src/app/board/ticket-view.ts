/** What a ticket nobody has started shows: the first message, the talk with Claude, or the ticket. */
export type TicketView = 'start' | 'planning' | 'ticket';

export interface ViewFacts {
  hasTicket: boolean;
  /** Something is written in the ticket's fields. */
  hasWords: boolean;
  /** The owner chose to write it themselves. */
  byHand: boolean;
  /** Claude is being opened. */
  opening: boolean;
  planner: boolean;
  /** Claude is on a turn, or waits for an answer in one. */
  working: boolean;
  hasPlan: boolean;
  /** Claude's box holds something unsent. */
  unsent: boolean;
  scrolledUp: boolean;
  /** The caret is in one of the ticket's fields. */
  editing: boolean;
  /** What the owner asked for with Open ticket (once planned) or Back to planning; null: neither. */
  asked: 'planning' | 'ticket' | null;
}

export function nextView(now: TicketView | null, f: ViewFacts): TicketView {
  if (f.asked) return f.asked;
  if (f.opening) return 'planning';
  // The field they are typing in must not go.
  if (f.editing && now === 'ticket') return 'ticket';
  if (!f.planner) return f.hasTicket || f.hasWords || f.byHand ? 'ticket' : 'start';
  if (!f.hasPlan || f.working) return 'planning';
  return now === 'planning' && (f.unsent || f.scrolledUp) ? 'planning' : 'ticket';
}

/** The plan is there and nothing is under way. */
const settled = (f: ViewFacts): boolean => f.planner && f.hasPlan && !f.working && !f.opening && !f.asked;

/** `nextView`, but a page that stayed on the talk stays: deleting the last word must not switch it. */
export function followView(was: { source: ViewFacts; value: TicketView } | undefined, f: ViewFacts): TicketView {
  if (was?.value === 'planning' && settled(was.source) && settled(f)) return 'planning';
  return nextView(was?.value ?? null, f);
}
