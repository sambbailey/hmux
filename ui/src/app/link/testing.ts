import { LinkState } from './link.service';

export const linkState = (over: Partial<LinkState> = {}): LinkState => ({
  phase: 'idle',
  base: 'master',
  tip: null,
  tickets: [],
  otherCommits: 0,
  additions: 0,
  deletions: 0,
  rewritten: false,
  skipped: false,
  outcome: null,
  fixing: null,
  undo: null,
  aheadOfOrigin: null,
  ...over,
});
