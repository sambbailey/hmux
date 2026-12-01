/**
 * Sent to a Claude tab to get the brief that seeds its next session.
 * The reply is shown to the user to edit before it is used.
 */
export const BRIEF_PROMPT = [
  'Write a handoff brief so a fresh session can pick this work up with no other context.',
  'Use exactly these headings, each followed by short bullet points:',
  '## Goal',
  '## Decisions made',
  '## Files in play',
  '## Next steps',
  '## Must not forget',
  'Reply with only the brief. Do not run tools and do not add anything before or after it.',
].join('\n');
