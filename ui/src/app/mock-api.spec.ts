import { vi } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), Channel: class {} }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));

import { MockHmuxApi } from './mock-api';

describe('mock board', () => {
  it('mock_has_plan_stages', async () => {
    const { tickets } = await new MockHmuxApi().boardState('w');
    const backlog = (stage: string) => tickets.find((t) => t.state === 'backlog' && t.planStage === stage);
    expect(backlog('talk')).toBeTruthy();
    expect(backlog('design')?.design).not.toBe('');
    const plan = backlog('approve');
    expect(plan?.kind).toBe('epic');
    expect(plan?.subtaskIds?.length).toBe(2);
    expect(plan?.planApprovedMs).toBeNull();
    const steps = plan!.plan;
    expect(new Set(steps.map((s) => s.sub))).toEqual(new Set(plan!.subtaskIds));
    expect(steps.some((s) => s.newFiles.length > 0)).toBe(true);
    for (const s of steps) for (const f of s.newFiles) expect(s.files).toContain(f);

    const building = tickets.find((t) => t.state === 'blocked' && t.planStage === 'approved')!;
    expect(building.plan.filter((s) => s.status === 'done').length).toBe(2);
    expect(building.plan.length).toBe(3);
    expect(building.planChange?.n).toBe(3);
    expect(building.planChange?.after.files).toContain('workspace.rs');
  });
});

describe('mock schedules', () => {
  it('has the three schedules of the mock, and a switch sticks', async () => {
    const api = new MockHmuxApi();
    const before = await api.triggerList('w');
    expect(before.triggers.map((t) => [t.name, t.enabled, t.last?.result])).toEqual([
      ['Nightly QA', true, 'nothing_to_do'],
      ['Update dependencies', true, 'needs_you'],
      ['Security pass', false, 'merged'],
    ]);
    const { id, name, schedule, description, acceptance } = before.triggers[0];
    await api.triggerUpdate('w', id, { name, schedule, description, acceptance, enabled: false });
    const after = (await api.triggerList('w')).triggers[0];
    expect([after.enabled, after.nextRunMs]).toEqual([false, null]);
  });
});

describe('mock simulators', () => {
  it('hand_back_leaves_nobody_holding_it_as_the_server_does', async () => {
    const api = new MockHmuxApi('simulators');
    const user = async () => (await api.listSimulators()).devices.find((d) => d.udid === 'MOCK-17')!.user;
    await api.takeOverSimulator('MOCK-17');
    expect((await user())?.by).toBe('owner');
    await api.handBackSimulator('MOCK-17');
    expect(await user()).toBeNull();
  });
});

describe('mock linked terminals', () => {
  it('links, guides and unlinks a terminal as the server does', async () => {
    const api = new MockHmuxApi();
    const ws = (await api.getState()).workspaces[0].id;
    const term = (await api.createAgent(ws, 'vm', 'shell')).id;
    await api.createAgent(ws, 'Fix login', 'claude');
    const tabs = async () => (await api.getState()).workspaces[0].agents;
    const agent = (await tabs()).find((a) => a.kind !== 'shell')!;
    const link = async () => (await tabs()).find((a) => a.id === term)!.link;
    await expect(api.linkTerminal(agent.id, agent.id)).rejects.toThrow();
    await api.linkTerminal(term, agent.id);
    expect(await link()).toEqual({ agentId: agent.id, name: agent.name, guide: false, opened: false });
    await api.setTerminalGuide(term, true);
    expect((await link())!.guide).toBe(true);
    await api.unlinkTerminal(term);
    expect(await link()).toBeUndefined();
  });
});

describe('mock team', () => {
  it('has a lead with four teammates, one asking and one with no job', async () => {
    const api = new MockHmuxApi('team');
    const subs = await api.acpSubagents('c1');
    expect(subs.map((s) => [s.name, s.teammate, s.agent.job ?? null, s.needsYou])).toEqual([
      ['ui', true, 'frontend', false],
      ['api', true, 'backend', false],
      ['tester', true, 'tests', true],
      ['helper', true, null, false],
    ]);
    const { blocks } = await api.acpBlocks('c1', 0);
    const calls = blocks.flatMap((b) => (b.kind === 'tool_use' ? [b.name] : []));
    expect(calls.filter((n) => n === 'mcp__hmux__spawn_agent').length).toBe(4);
    expect(calls).toContain('mcp__hmux__message_agent');
    expect(blocks.some((b) => b.kind === 'note' && b.text.startsWith('[Teammate "api" says:'))).toBe(true);
  });
});
