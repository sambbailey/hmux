import { BRIEF_PROMPT } from './handoff';

describe('BRIEF_PROMPT', () => {
  it('asks_for_all_five_headings_and_only_the_brief', () => {
    for (const h of ['Goal', 'Decisions made', 'Files in play', 'Next steps', 'Must not forget']) expect(BRIEF_PROMPT).toContain(h);
    expect(BRIEF_PROMPT.toLowerCase()).toContain('only the brief');
  });
});
