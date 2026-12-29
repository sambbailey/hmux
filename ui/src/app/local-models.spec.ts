import { agentOfAgent, modelMark, modelSize, usageAgentOf } from './local-models';
import { BRAND_ICONS } from './brand-icons';
import { AgentDto } from './api.service';

const tab = (acpAgent: AgentDto['acpAgent']): AgentDto => ({ id: 'a', name: 'n', status: 'idle', kind: 'acp', acpAgent });

describe('local models', () => {
  it('wears the logo of the model maker, else Ollama', () => {
    expect(modelMark('qwen3.8:27b')).toEqual({ name: 'Qwen', icon: BRAND_ICONS.qwen.path });
    expect(modelMark('gemma4:26b-a4b-it-qat')).toEqual({ name: 'Gemma', icon: BRAND_ICONS['gemma-google'].path });
    for (const id of [null, undefined, 'foo:1b']) expect(modelMark(id)).toEqual({ name: 'Ollama', icon: BRAND_ICONS.ollama.path });
  });

  it('says how big a model is', () => {
    expect(modelSize(16_000_000_000)).toBe('15 GB');
    expect(modelSize(10_000_000_000)).toBe('9.3 GB');
  });

  it('has no meter: a Local tab shows none of its own', () => {
    expect(usageAgentOf(tab('local'))).toBeNull();
    expect(usageAgentOf(tab('grok'))).toBe('grok');
    expect(agentOfAgent(tab('local'))).toBe('local');
  });
});
