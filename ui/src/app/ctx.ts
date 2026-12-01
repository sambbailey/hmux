import { AgentDto } from './api.service';
import { showsModel } from './model';

/** Colour step of the context readout: amber from 70%, red from 90%. */
export type CtxLevel = 'ok' | 'warn' | 'danger';

export const CTX_WARN = 70;
export const CTX_DANGER = 90;

export function ctxLevel(pct: number): CtxLevel {
  if (pct >= CTX_DANGER) return 'danger';
  if (pct >= CTX_WARN) return 'warn';
  return 'ok';
}

/** The readout is for Claude tabs that reported a context usage (0% counts). */
export function showsCtx(agent: AgentDto): boolean {
  return showsModel(agent) && typeof agent.contextPct === 'number' && Number.isFinite(agent.contextPct);
}

/** The Claude tab's pill offers Compact / handoff from the amber step up. */
export function canActOnCtx(pct: number | null): boolean {
  return pct !== null && pct >= CTX_WARN;
}
