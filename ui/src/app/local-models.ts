import { AgentDto, AgentId } from './api.service';
import { BRAND_ICONS } from './brand-icons';
import { harnessOf } from './harness';

/** A model maker's logo, by the start of its Ollama id. */
const MAKERS = [
  { prefix: 'qwen', name: 'Qwen', icon: BRAND_ICONS.qwen.path },
  { prefix: 'gemma', name: 'Gemma', icon: BRAND_ICONS['gemma-google'].path },
];

/** The mark a Local tab wears: its model maker's logo, Ollama's when unknown. */
export function modelMark(modelId: string | null | undefined): { name: string; icon: string } {
  const m = MAKERS.find((x) => modelId?.startsWith(x.prefix));
  return m ? { name: m.name, icon: m.icon } : { name: 'Ollama', icon: BRAND_ICONS.ollama.path };
}

/** A model's size on disk: `15 GB`, `9.3 GB`. */
export function modelSize(bytes: number): string {
  const gb = bytes / 2 ** 30;
  return `${gb < 10 ? Math.round(gb * 10) / 10 : Math.round(gb)} GB`;
}

/** The agent a tab runs on; hmux's Claude tab and Claude Code are both `claude`. */
export function agentOfAgent(a: Pick<AgentDto, 'kind' | 'acpAgent'>): AgentId {
  return harnessOf(a)?.id ?? 'claude';
}

/** Whose plan limits the usage meter shows for a tab; null is Claude's (Local has no limit). */
export function usageAgentOf(a: Pick<AgentDto, 'kind' | 'acpAgent'>): 'codex' | 'grok' | null {
  const id = harnessOf(a)?.id;
  return id === 'codex' || id === 'grok' ? id : null;
}
