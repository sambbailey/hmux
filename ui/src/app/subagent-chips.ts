import type { SubagentDto } from './api.service';

/** Running, or only silent for a while: it may still be at work. */
export function atWork(s: SubagentDto): boolean {
  return s.running || s.silent === true;
}
