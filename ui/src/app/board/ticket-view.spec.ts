import { TicketView, ViewFacts, followView, nextView } from './ticket-view';

const facts = (over: Partial<ViewFacts> = {}): ViewFacts => ({
  hasTicket: true, hasWords: true, byHand: false, opening: false,
  planner: true, working: false, hasPlan: true,
  unsent: false, scrolledUp: false, editing: false, asked: null, ...over,
});
const blank = { hasTicket: false, hasWords: false, planner: false, hasPlan: false };

describe('nextView', () => {
  it.each<[string, TicketView | null, Partial<ViewFacts>, TicketView]>([
    ['what was asked for wins', 'ticket', { asked: 'planning' }, 'planning'],
    ['what was asked for wins, while Claude works too', 'planning', { asked: 'ticket', working: true }, 'ticket'],
    ['a blank page starts', null, blank, 'start'],
    ['sending the first message is planning at once', 'start', { ...blank, opening: true }, 'planning'],
    ['a planner that could not start leaves the ticket', 'planning', { planner: false, hasPlan: false }, 'ticket'],
    ['or the blank page, when nothing was saved', 'planning', blank, 'start'],
    ['words without a ticket yet', null, { ...blank, hasWords: true }, 'ticket'],
    ['written by hand, before a word', 'start', { ...blank, byHand: true }, 'ticket'],
    ['a draft reopened with a live planner and no plan', null, { hasPlan: false }, 'planning'],
    ['the plan is saved, but Claude is still going', 'planning', { working: true }, 'planning'],
    ['a change was asked for', 'ticket', { working: true }, 'planning'],
    ['a change was asked for, but the owner is in a field', 'ticket', { working: true, editing: true }, 'ticket'],
    ['Claude is done and nothing holds the page', 'planning', {}, 'ticket'],
    ['the owner is typing', 'planning', { unsent: true }, 'planning'],
    ['the owner is reading further up', 'planning', { scrolledUp: true }, 'planning'],
    ['reopened with a plan and unsent text', null, { unsent: true }, 'ticket'],
  ])('%s', (_, now, f, want) => expect(nextView(now, facts(f))).toBe(want));
});

describe('followView', () => {
  const run = (...steps: Partial<ViewFacts>[]) =>
    steps.reduce<{ source: ViewFacts; value: TicketView }[]>((all, s) => {
      const source = facts(s);
      return [...all, { source, value: followView(all.at(-1), source) }];
    }, []).map((s) => s.value);

  it('a page that stayed does not switch when the text is deleted', () => {
    expect(run({ working: true, unsent: true }, { unsent: true }, {}, { scrolledUp: true }, {})).toEqual(['planning', 'planning', 'planning', 'planning', 'planning']);
  });

  it('until the owner opens the ticket, or Claude finishes again', () => {
    expect(run({ working: true, unsent: true }, { unsent: true }, { asked: 'ticket' })).toEqual(['planning', 'planning', 'ticket']);
    expect(run({ working: true, unsent: true }, { unsent: true }, { working: true }, {})).toEqual(['planning', 'planning', 'planning', 'ticket']);
  });

  it('a change goes to planning and back', () => {
    expect(run({}, { working: true }, {})).toEqual(['ticket', 'planning', 'ticket']);
  });
});
