import { ticketTitle } from './ticket-title';

describe('ticketTitle', () => {
  it('is the first line with words, cut on a word boundary at 60 characters', () => {
    expect(ticketTitle('\n  Snooze a toast \nmore')).toBe('Snooze a toast');
    expect(ticketTitle('')).toBe('');
    const long = ticketTitle('Let me put off a needs-you toast for ten minutes when I am busy with something else');
    expect(long).toBe('Let me put off a needs-you toast for ten minutes when I am');
  });

  it('uses the first line', () => expect(ticketTitle('add commands\nmore text')).toBe('add commands'));
  it('cuts long text at 60 chars on a word boundary', () => {
    const t = ticketTitle('add commands to the workspaces so it can run web, api, all the different commands to run stuff');
    expect(t).toBe('add commands to the workspaces so it can run web, api, all');
  });
  it('hard-cuts a single long word', () => expect(ticketTitle('x'.repeat(80))).toBe('x'.repeat(60)));
});
